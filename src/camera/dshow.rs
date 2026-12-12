//! Windows DirectShow camera enumeration and capture for virtual cameras
//! (such as NVIDIA Broadcast and OBS Virtual Camera) that do not register as
//! Media Foundation hardware sources.

use std::mem::ManuallyDrop;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use windows::Win32::Foundation::{E_FAIL, E_NOTIMPL, E_POINTER, S_FALSE, S_OK};
use windows::Win32::Media::DirectShow::{
    FILTER_INFO, FILTER_STATE, IAMStreamConfig, IBaseFilter, IBaseFilter_Impl,
    ICaptureGraphBuilder2, ICreateDevEnum, IEnumMediaTypes, IEnumPins, IEnumPins_Impl,
    IFilterGraph, IGraphBuilder, IMediaControl, IMediaFilter_Impl, IMediaSample, IMemAllocator,
    IMemInputPin, IMemInputPin_Impl, IPin, IPin_Impl, PIN_DIRECTION, PIN_INFO, PINDIR_INPUT,
    State_Paused, State_Running, State_Stopped,
};
use windows::Win32::Media::IReferenceClock;
use windows::Win32::Media::MediaFoundation::{
    AM_MEDIA_TYPE, CLSID_CaptureGraphBuilder2, CLSID_FilterGraph, CLSID_SystemDeviceEnum,
    CLSID_VideoInputDeviceCategory, FORMAT_VideoInfo, MEDIASUBTYPE_IYUV, MEDIASUBTYPE_MJPG,
    MEDIASUBTYPE_NV12, MEDIASUBTYPE_RGB24, MEDIASUBTYPE_RGB32, MEDIASUBTYPE_YUY2, MEDIATYPE_Video,
    PIN_CATEGORY_CAPTURE, VIDEOINFOHEADER,
};
use windows::Win32::System::Com::StructuredStorage::IPropertyBag;
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    IEnumMoniker, IMoniker, IPersist_Impl,
};
use windows::Win32::System::Variant::{VARIANT, VariantClear};
use windows::core::{AsImpl, GUID, HRESULT, Interface, OutRef, PCWSTR, PWSTR, Ref, implement, w};

use super::{Mode, Pixel};

const DSHOW_PREFIX: &str = "ds:";
const READ_TIMEOUT: Duration = Duration::from_millis(100);

const MEDIASUBTYPE_I420: GUID = GUID::from_values(
    0x3032_3449,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
);

const VFW_E_NOT_CONNECTED: HRESULT = HRESULT(0x8004_0209_u32 as i32);
const VFW_E_NO_ALLOCATOR: HRESULT = HRESULT(0x8004_020A_u32 as i32);
const VFW_E_TYPE_NOT_ACCEPTED: HRESULT = HRESULT(0x8004_022A_u32 as i32);

pub fn is_dshow_id(id: &str) -> Option<&str> {
    id.strip_prefix(DSHOW_PREFIX)
}

fn init_com() {
    // Ignore RPC_E_CHANGED_MODE if the calling thread already initialized COM as STA.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

fn read_friendly_name(moniker: &IMoniker) -> Option<String> {
    unsafe {
        let bag: IPropertyBag = moniker.BindToStorage(None, None).ok()?;
        let mut var = VARIANT::default();
        if bag.Read(w!("FriendlyName"), &mut var, None).is_err() {
            return None;
        }
        let name = var.to_string();
        let _ = VariantClear(&mut var);
        let trimmed = name.trim().to_owned();
        (!trimmed.is_empty()).then_some(trimmed)
    }
}

fn enumerate_monikers() -> Vec<(String, IMoniker)> {
    init_com();
    unsafe {
        let Ok(dev_enum): Result<ICreateDevEnum, _> =
            CoCreateInstance(&CLSID_SystemDeviceEnum, None, CLSCTX_INPROC_SERVER)
        else {
            return Vec::new();
        };
        let mut enum_moniker: Option<IEnumMoniker> = None;
        if dev_enum
            .CreateClassEnumerator(&CLSID_VideoInputDeviceCategory, &mut enum_moniker, 0)
            .is_err()
        {
            return Vec::new();
        }
        let Some(enum_moniker) = enum_moniker else {
            return Vec::new();
        };
        let mut out = Vec::new();
        let mut slot = [None];
        while enum_moniker.Next(&mut slot, None) == S_OK {
            if let Some(moniker) = slot[0].take()
                && let Some(name) = read_friendly_name(&moniker)
            {
                out.push((name, moniker));
            }
        }
        out
    }
}

/// Lists DirectShow video capture devices as `("ds:<name>", "<name>")`.
pub fn list() -> Vec<(String, String)> {
    enumerate_monikers()
        .into_iter()
        .map(|(name, _)| (format!("{DSHOW_PREFIX}{name}"), name))
        .collect()
}

#[derive(Clone, Copy)]
struct FormatInfo {
    pixel: Pixel,
    bgra: bool,
    width: u32,
    height: u32,
    bottom_up: bool,
    fps: u32,
}

fn parse_media_type(mt: &AM_MEDIA_TYPE) -> Option<FormatInfo> {
    if mt.majortype != MEDIATYPE_Video
        || mt.formattype != FORMAT_VideoInfo
        || mt.pbFormat.is_null()
        || (mt.cbFormat as usize) < std::mem::size_of::<VIDEOINFOHEADER>()
    {
        return None;
    }
    let (pixel, bgra) = if mt.subtype == MEDIASUBTYPE_NV12 {
        (Pixel::Nv12, false)
    } else if mt.subtype == MEDIASUBTYPE_YUY2 {
        (Pixel::Yuyv, false)
    } else if mt.subtype == MEDIASUBTYPE_I420 || mt.subtype == MEDIASUBTYPE_IYUV {
        (Pixel::I420, false)
    } else if mt.subtype == MEDIASUBTYPE_MJPG {
        (Pixel::Mjpeg, false)
    } else if mt.subtype == MEDIASUBTYPE_RGB24 {
        (Pixel::Bgr, false)
    } else if mt.subtype == MEDIASUBTYPE_RGB32 {
        (Pixel::Bgr, true)
    } else {
        return None;
    };
    let vih = unsafe { &*(mt.pbFormat.cast::<VIDEOINFOHEADER>()) };
    let width = vih.bmiHeader.biWidth.unsigned_abs();
    let raw_h = vih.bmiHeader.biHeight;
    let height = raw_h.unsigned_abs();
    if width < 2 || height < 2 {
        return None;
    }
    let fps = if vih.AvgTimePerFrame > 0 {
        (10_000_000_i64 / vih.AvgTimePerFrame).clamp(1, 120) as u32
    } else {
        30
    };
    let bottom_up = matches!(pixel, Pixel::Bgr) && raw_h > 0;
    Some(FormatInfo {
        pixel,
        bgra,
        width,
        height,
        bottom_up,
        fps,
    })
}

unsafe fn free_media_type(mt: &mut AM_MEDIA_TYPE) {
    if !mt.pbFormat.is_null() {
        unsafe { CoTaskMemFree(Some(mt.pbFormat.cast())) };
        mt.pbFormat = std::ptr::null_mut();
        mt.cbFormat = 0;
    }
    mt.pUnk = ManuallyDrop::new(None);
}

unsafe fn copy_media_type(
    dst: *mut AM_MEDIA_TYPE,
    src: &AM_MEDIA_TYPE,
) -> windows::core::Result<()> {
    unsafe {
        *dst = AM_MEDIA_TYPE {
            majortype: src.majortype,
            subtype: src.subtype,
            bFixedSizeSamples: src.bFixedSizeSamples,
            bTemporalCompression: src.bTemporalCompression,
            lSampleSize: src.lSampleSize,
            formattype: src.formattype,
            pUnk: ManuallyDrop::new(None),
            cbFormat: src.cbFormat,
            pbFormat: std::ptr::null_mut(),
        };
        if !src.pbFormat.is_null() && src.cbFormat > 0 {
            let mem = windows::Win32::System::Com::CoTaskMemAlloc(src.cbFormat as usize);
            if mem.is_null() {
                return Err(E_POINTER.into());
            }
            std::ptr::copy_nonoverlapping(src.pbFormat, mem.cast(), src.cbFormat as usize);
            (*dst).pbFormat = mem.cast();
        }
    }
    Ok(())
}

struct CapturedFrame {
    data: Vec<u8>,
    info: FormatInfo,
}

#[implement(IBaseFilter)]
struct SinkFilter {
    state: Mutex<FILTER_STATE>,
    graph: Mutex<usize>,
    pin: Mutex<Option<IPin>>,
}

impl SinkFilter {
    fn new() -> Self {
        Self {
            state: Mutex::new(State_Stopped),
            graph: Mutex::new(0),
            pin: Mutex::new(None),
        }
    }
}

impl IPersist_Impl for SinkFilter_Impl {
    fn GetClassID(&self) -> windows::core::Result<GUID> {
        Ok(GUID::zeroed())
    }
}

impl IMediaFilter_Impl for SinkFilter_Impl {
    fn Stop(&self) -> windows::core::Result<()> {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = State_Stopped;
        Ok(())
    }

    fn Pause(&self) -> windows::core::Result<()> {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = State_Paused;
        Ok(())
    }

    fn Run(&self, _tstart: i64) -> windows::core::Result<()> {
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = State_Running;
        Ok(())
    }

    fn GetState(&self, _timeout_ms: u32) -> windows::core::Result<FILTER_STATE> {
        Ok(*self.state.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn SetSyncSource(&self, _pclock: Ref<IReferenceClock>) -> windows::core::Result<()> {
        Ok(())
    }

    fn GetSyncSource(&self) -> windows::core::Result<IReferenceClock> {
        Err(E_NOTIMPL.into())
    }
}

impl IBaseFilter_Impl for SinkFilter_Impl {
    fn EnumPins(&self) -> windows::core::Result<IEnumPins> {
        let pin = self
            .pin
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .ok_or(E_FAIL)?;
        let enum_pins: IEnumPins = PinEnum {
            pin,
            done: AtomicBool::new(false),
        }
        .into();
        Ok(enum_pins)
    }

    fn FindPin(&self, id: &PCWSTR) -> windows::core::Result<IPin> {
        let name = unsafe { id.to_string().unwrap_or_default() };
        if name == "In" {
            self.pin
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone()
                .ok_or_else(|| E_FAIL.into())
        } else {
            Err(E_FAIL.into())
        }
    }

    fn QueryFilterInfo(&self, pinfo: *mut FILTER_INFO) -> windows::core::Result<()> {
        if pinfo.is_null() {
            return Err(E_POINTER.into());
        }
        let mut ach_name = [0u16; 128];
        for (dst, src) in ach_name.iter_mut().zip("ZapFastSink".encode_utf16()) {
            *dst = src;
        }
        let graph_ptr = *self.graph.lock().unwrap_or_else(|e| e.into_inner());
        let pgraph = if graph_ptr != 0 {
            let borrowed = unsafe { &*(&graph_ptr as *const usize as *const IFilterGraph) };
            ManuallyDrop::new(Some(borrowed.clone()))
        } else {
            ManuallyDrop::new(None)
        };
        unsafe {
            *pinfo = FILTER_INFO {
                achName: ach_name,
                pGraph: pgraph,
            };
        }
        Ok(())
    }

    fn JoinFilterGraph(
        &self,
        pgraph: Ref<IFilterGraph>,
        _pname: &PCWSTR,
    ) -> windows::core::Result<()> {
        let raw = pgraph.as_ref().map_or(0usize, |g| g.as_raw() as usize);
        *self.graph.lock().unwrap_or_else(|e| e.into_inner()) = raw;
        Ok(())
    }

    fn QueryVendorInfo(&self) -> windows::core::Result<PWSTR> {
        Err(E_NOTIMPL.into())
    }
}

#[implement(IEnumPins)]
struct PinEnum {
    pin: IPin,
    done: AtomicBool,
}

impl IEnumPins_Impl for PinEnum_Impl {
    fn Next(&self, cpins: u32, pppins: *mut Option<IPin>, pcfetched: *mut u32) -> HRESULT {
        if pppins.is_null() {
            return E_POINTER;
        }
        if cpins == 0 || self.done.swap(true, Ordering::Relaxed) {
            if !pcfetched.is_null() {
                unsafe { *pcfetched = 0 };
            }
            return S_FALSE;
        }
        unsafe {
            std::ptr::write(pppins, Some(self.pin.clone()));
            if !pcfetched.is_null() {
                *pcfetched = 1;
            }
        }
        S_OK
    }

    fn Skip(&self, cpins: u32) -> windows::core::Result<()> {
        if cpins > 0 {
            self.done.store(true, Ordering::Relaxed);
        }
        Ok(())
    }

    fn Reset(&self) -> windows::core::Result<()> {
        self.done.store(false, Ordering::Relaxed);
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IEnumPins> {
        let cloned: IEnumPins = PinEnum {
            pin: self.pin.clone(),
            done: AtomicBool::new(self.done.load(Ordering::Relaxed)),
        }
        .into();
        Ok(cloned)
    }
}

struct PinState {
    connected: Option<IPin>,
    media_type: Option<AM_MEDIA_TYPE>,
    format: Option<FormatInfo>,
}

impl Drop for PinState {
    fn drop(&mut self) {
        if let Some(mut mt) = self.media_type.take() {
            unsafe { free_media_type(&mut mt) };
        }
    }
}

#[implement(IPin, IMemInputPin)]
struct SinkPin {
    filter: IBaseFilter,
    state: Mutex<PinState>,
    tx: Mutex<mpsc::SyncSender<CapturedFrame>>,
    stopping: Arc<AtomicBool>,
}

impl IPin_Impl for SinkPin_Impl {
    fn Connect(
        &self,
        _preceivepin: Ref<IPin>,
        _pmt: *const AM_MEDIA_TYPE,
    ) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn ReceiveConnection(
        &self,
        pconnector: Ref<IPin>,
        pmt: *const AM_MEDIA_TYPE,
    ) -> windows::core::Result<()> {
        if pmt.is_null() {
            return Err(E_POINTER.into());
        }
        let connector = pconnector.as_ref().ok_or(E_POINTER)?.clone();
        let mt = unsafe { &*pmt };
        let Some(info) = parse_media_type(mt) else {
            return Err(VFW_E_TYPE_NOT_ACCEPTED.into());
        };
        let mut copied = AM_MEDIA_TYPE::default();
        unsafe { copy_media_type(&mut copied, mt)? };
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(mut old) = state.media_type.take() {
            unsafe { free_media_type(&mut old) };
        }
        state.connected = Some(connector);
        state.media_type = Some(copied);
        state.format = Some(info);
        Ok(())
    }

    fn Disconnect(&self) -> windows::core::Result<()> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.connected = None;
        if let Some(mut old) = state.media_type.take() {
            unsafe { free_media_type(&mut old) };
        }
        state.format = None;
        Ok(())
    }

    fn ConnectedTo(&self) -> windows::core::Result<IPin> {
        self.state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .connected
            .clone()
            .ok_or_else(|| VFW_E_NOT_CONNECTED.into())
    }

    fn ConnectionMediaType(&self, pmt: *mut AM_MEDIA_TYPE) -> windows::core::Result<()> {
        if pmt.is_null() {
            return Err(E_POINTER.into());
        }
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mt = state.media_type.as_ref().ok_or(VFW_E_NOT_CONNECTED)?;
        unsafe { copy_media_type(pmt, mt) }
    }

    fn QueryPinInfo(&self, pinfo: *mut PIN_INFO) -> windows::core::Result<()> {
        if pinfo.is_null() {
            return Err(E_POINTER.into());
        }
        let mut ach_name = [0u16; 128];
        for (dst, src) in ach_name.iter_mut().zip("In".encode_utf16()) {
            *dst = src;
        }
        unsafe {
            *pinfo = PIN_INFO {
                pFilter: ManuallyDrop::new(Some(self.filter.clone())),
                dir: PINDIR_INPUT,
                achName: ach_name,
            };
        }
        Ok(())
    }

    fn QueryDirection(&self) -> windows::core::Result<PIN_DIRECTION> {
        Ok(PINDIR_INPUT)
    }

    fn QueryId(&self) -> windows::core::Result<PWSTR> {
        let wide: Vec<u16> = "In".encode_utf16().chain(std::iter::once(0)).collect();
        let mem = unsafe { windows::Win32::System::Com::CoTaskMemAlloc(wide.len() * 2) };
        if mem.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            std::ptr::copy_nonoverlapping(wide.as_ptr(), mem.cast::<u16>(), wide.len());
        }
        Ok(PWSTR(mem.cast()))
    }

    fn QueryAccept(&self, pmt: *const AM_MEDIA_TYPE) -> HRESULT {
        if pmt.is_null() {
            return S_FALSE;
        }
        let mt = unsafe { &*pmt };
        if parse_media_type(mt).is_some() {
            S_OK
        } else {
            S_FALSE
        }
    }

    fn EnumMediaTypes(&self) -> windows::core::Result<IEnumMediaTypes> {
        Err(E_NOTIMPL.into())
    }

    fn QueryInternalConnections(
        &self,
        _appin: OutRef<'_, IPin>,
        npin: *mut u32,
    ) -> windows::core::Result<()> {
        if !npin.is_null() {
            unsafe { *npin = 0 };
        }
        Ok(())
    }

    fn EndOfStream(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn BeginFlush(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn EndFlush(&self) -> windows::core::Result<()> {
        Ok(())
    }

    fn NewSegment(&self, _tstart: i64, _tstop: i64, _drate: f64) -> windows::core::Result<()> {
        Ok(())
    }
}

impl IMemInputPin_Impl for SinkPin_Impl {
    fn GetAllocator(&self) -> windows::core::Result<IMemAllocator> {
        Err(VFW_E_NO_ALLOCATOR.into())
    }

    fn NotifyAllocator(
        &self,
        _pallocator: Ref<IMemAllocator>,
        _breadonly: windows::core::BOOL,
    ) -> windows::core::Result<()> {
        Ok(())
    }

    fn GetAllocatorRequirements(
        &self,
    ) -> windows::core::Result<windows::Win32::Media::DirectShow::ALLOCATOR_PROPERTIES> {
        Err(E_NOTIMPL.into())
    }

    fn Receive(&self, psample: Ref<IMediaSample>) -> windows::core::Result<()> {
        if self.stopping.load(Ordering::Relaxed) {
            return Ok(());
        }
        let sample = psample.as_ref().ok_or(E_POINTER)?;
        let len = unsafe { sample.GetActualDataLength() };
        if len <= 0 {
            return Ok(());
        }
        let ptr = unsafe { sample.GetPointer()? };
        let info = self.state.lock().unwrap_or_else(|e| e.into_inner()).format;
        let Some(info) = info else {
            return Ok(());
        };
        let bytes = unsafe { std::slice::from_raw_parts(ptr, len as usize) }.to_vec();
        if let Ok(tx) = self.tx.lock() {
            let _ = tx.try_send(CapturedFrame { data: bytes, info });
        }
        Ok(())
    }

    fn ReceiveMultiple(
        &self,
        psamples: *const Option<IMediaSample>,
        nsamples: i32,
    ) -> windows::core::Result<i32> {
        let mut processed = 0;
        if !psamples.is_null() && nsamples > 0 {
            let slice = unsafe { std::slice::from_raw_parts(psamples, nsamples as usize) };
            for sample in slice.iter().flatten() {
                if self.Receive(Ref::from(sample)).is_ok() {
                    processed += 1;
                }
            }
        }
        Ok(processed)
    }

    fn ReceiveCanBlock(&self) -> windows::core::Result<()> {
        Err(S_FALSE.into())
    }
}

pub struct Camera {
    control: IMediaControl,
    rx: mpsc::Receiver<CapturedFrame>,
    stopping: Arc<AtomicBool>,
    mode: Mode,
}

impl Camera {
    pub fn open(name: &str, budget: (usize, usize), fps: u32) -> Result<Self, String> {
        init_com();
        let (_, moniker) = enumerate_monikers()
            .into_iter()
            .find(|(found, _)| found == name)
            .ok_or_else(|| format!("the camera \"{name}\" is no longer connected"))?;
        unsafe {
            let source: IBaseFilter = moniker
                .BindToObject(None, None)
                .map_err(|e| format!("the DirectShow camera could not be opened: {e}"))?;
            let graph: IGraphBuilder =
                CoCreateInstance(&CLSID_FilterGraph, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("DirectShow filter graph failed: {e}"))?;
            let builder: ICaptureGraphBuilder2 =
                CoCreateInstance(&CLSID_CaptureGraphBuilder2, None, CLSCTX_INPROC_SERVER)
                    .map_err(|e| format!("DirectShow capture builder failed: {e}"))?;
            builder
                .SetFiltergraph(&graph)
                .map_err(|e| format!("DirectShow SetFiltergraph failed: {e}"))?;
            graph
                .AddFilter(&source, w!("VideoCapture"))
                .map_err(|e| format!("DirectShow AddFilter failed: {e}"))?;

            let mut selected_mode = None;
            let mut config_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
            if builder
                .FindInterface(
                    Some(&PIN_CATEGORY_CAPTURE),
                    Some(&MEDIATYPE_Video),
                    &source,
                    &IAMStreamConfig::IID,
                    &mut config_ptr,
                )
                .is_ok()
                && !config_ptr.is_null()
            {
                let config = IAMStreamConfig::from_raw(config_ptr);
                selected_mode = configure_stream(&config, budget, fps);
            }

            let (tx, rx) = mpsc::sync_channel::<CapturedFrame>(2);
            let stopping = Arc::new(AtomicBool::new(false));
            let sink_impl = SinkFilter::new();
            let sink_filter: IBaseFilter = sink_impl.into();
            let sink_pin: IPin = SinkPin {
                filter: sink_filter.clone(),
                state: Mutex::new(PinState {
                    connected: None,
                    media_type: None,
                    format: None,
                }),
                tx: Mutex::new(tx),
                stopping: Arc::clone(&stopping),
            }
            .into();
            // Store the pin on the filter before adding to the graph.
            let filter_ref: &SinkFilter = sink_filter.as_impl();
            *filter_ref.pin.lock().unwrap_or_else(|e| e.into_inner()) = Some(sink_pin.clone());

            graph
                .AddFilter(&sink_filter, w!("ZapFastSink"))
                .map_err(|e| format!("DirectShow AddFilter(sink) failed: {e}"))?;
            builder
                .RenderStream(
                    Some(&PIN_CATEGORY_CAPTURE),
                    &MEDIATYPE_Video,
                    &source,
                    None,
                    &sink_filter,
                )
                .map_err(|e| format!("the DirectShow camera could not connect: {e}"))?;

            let pin_ref: &SinkPin = sink_pin.as_impl();
            let negotiated = pin_ref
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .format;
            let mode = match (negotiated, selected_mode) {
                (Some(info), _) => Mode {
                    width: info.width,
                    height: info.height,
                    fps: info.fps,
                    pixel: info.pixel,
                },
                (None, Some(mode)) => mode,
                (None, None) => Mode {
                    width: budget.0 as u32,
                    height: budget.1 as u32,
                    fps,
                    pixel: Pixel::Bgr,
                },
            };

            let control: IMediaControl = graph
                .cast()
                .map_err(|e| format!("DirectShow IMediaControl failed: {e}"))?;
            control
                .Run()
                .map_err(|e| format!("the DirectShow camera could not start: {e}"))?;

            Ok(Self {
                control,
                rx,
                stopping,
                mode,
            })
        }
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn read<R>(
        &mut self,
        convert: impl FnOnce(Pixel, &[u8], usize, usize, usize) -> R,
    ) -> Result<R, String> {
        loop {
            if self.stopping.load(Ordering::Relaxed) {
                return Err("camera stopped".to_owned());
            }
            match self.rx.recv_timeout(READ_TIMEOUT) {
                Ok(frame) => {
                    let w = frame.info.width as usize;
                    let h = frame.info.height as usize;
                    if frame.info.bgra || frame.info.bottom_up {
                        let bgr =
                            normalize_bgr(&frame.data, w, h, frame.info.bgra, frame.info.bottom_up);
                        return Ok(convert(Pixel::Bgr, &bgr, w, h, w));
                    }
                    return Ok(convert(frame.info.pixel, &frame.data, w, h, w));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("the DirectShow camera disconnected".to_owned());
                }
            }
        }
    }

    pub fn stop(&mut self) {
        self.stopping.store(true, Ordering::Relaxed);
        unsafe {
            let _ = self.control.Stop();
        }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        self.stop();
    }
}

fn normalize_bgr(data: &[u8], width: usize, height: usize, bgra: bool, bottom_up: bool) -> Vec<u8> {
    let src_bpp = if bgra { 4 } else { 3 };
    let src_stride = width * src_bpp;
    if data.len() < src_stride * height {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(width * height * 3);
    for row in 0..height {
        let src_row = if bottom_up { height - 1 - row } else { row };
        let line = &data[src_row * src_stride..(src_row + 1) * src_stride];
        if bgra {
            for px in line.chunks_exact(4) {
                out.extend_from_slice(&px[..3]);
            }
        } else {
            out.extend_from_slice(line);
        }
    }
    out
}

unsafe fn configure_stream(
    config: &IAMStreamConfig,
    budget: (usize, usize),
    fps: u32,
) -> Option<Mode> {
    let mut count = 0i32;
    let mut size = 0i32;
    if unsafe { config.GetNumberOfCapabilities(&mut count, &mut size) }.is_err()
        || count <= 0
        || size <= 0
    {
        return None;
    }
    let mut scc = vec![0u8; size as usize];
    let mut candidates: Vec<(Mode, *mut AM_MEDIA_TYPE)> = Vec::new();
    for i in 0..count {
        let mut pmt: *mut AM_MEDIA_TYPE = std::ptr::null_mut();
        if unsafe { config.GetStreamCaps(i, &mut pmt, scc.as_mut_ptr()) }.is_ok() && !pmt.is_null()
        {
            if let Some(info) = parse_media_type(unsafe { &*pmt }) {
                let mode = Mode {
                    width: info.width,
                    height: info.height,
                    fps: info.fps,
                    pixel: info.pixel,
                };
                candidates.push((mode, pmt));
            } else {
                unsafe {
                    free_media_type(&mut *pmt);
                    CoTaskMemFree(Some(pmt.cast()));
                }
            }
        }
    }
    let modes: Vec<Mode> = candidates.iter().map(|(m, _)| *m).collect();
    let chosen = super::choose_mode(&modes, budget, fps);
    if let Some(wanted) = chosen {
        for (mode, pmt) in &candidates {
            if *mode == wanted {
                let _ = unsafe { config.SetFormat(*pmt) };
                break;
            }
        }
    }
    for (_, pmt) in candidates {
        unsafe {
            free_media_type(&mut *pmt);
            CoTaskMemFree(Some(pmt.cast()));
        }
    }
    chosen
}
