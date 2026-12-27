use ::windows::Win32::Graphics::Gdi::*;
use jambatan_core::std_feature as f;

/// Driver settings: the public DEVMODE followed by the driver's private data,
/// which must travel with it untouched.
#[derive(Clone)]
pub struct DevMode(Vec<u64>);

impl DevMode {
    pub fn with_capacity(bytes: usize) -> Self {
        Self(vec![0; bytes.max(size_of::<DEVMODEW>()).div_ceil(8)])
    }

    pub fn from_bytes(b: &[u8]) -> Option<Self> {
        // Up to and including dmDriverExtra.
        if b.len() < 72 {
            return None;
        }
        let mut d = Self::with_capacity(b.len());
        unsafe { std::ptr::copy_nonoverlapping(b.as_ptr(), d.0.as_mut_ptr().cast::<u8>(), b.len()) };
        (d.len() <= b.len() && d.get_ref().dmSize >= 72).then_some(d)
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let len = self.len().min(self.0.len() * 8);
        unsafe { std::slice::from_raw_parts(self.0.as_ptr().cast::<u8>(), len) }.to_vec()
    }

    pub fn len(&self) -> usize {
        let d = self.get_ref();
        d.dmSize as usize + d.dmDriverExtra as usize
    }

    pub fn as_ptr(&self) -> *const DEVMODEW {
        self.0.as_ptr().cast()
    }

    pub fn as_mut_ptr(&mut self) -> *mut DEVMODEW {
        self.0.as_mut_ptr().cast()
    }

    pub fn get_ref(&self) -> &DEVMODEW {
        // The buffer is aligned, zero-filled and at least one DEVMODEW long.
        unsafe { &*self.as_ptr() }
    }

    fn get_mut(&mut self) -> &mut DEVMODEW {
        unsafe { &mut *self.as_mut_ptr() }
    }

    pub fn same_driver(&self, other: &DevMode) -> bool {
        let (a, b) = (self.get_ref(), other.get_ref());
        a.dmDriverVersion == b.dmDriverVersion && a.dmSize == b.dmSize && a.dmDriverExtra == b.dmDriverExtra
    }

    pub fn has(&self, field: DEVMODE_FIELD_FLAGS) -> bool {
        self.get_ref().dmFields.contains(field)
    }

    fn mark(&mut self, field: DEVMODE_FIELD_FLAGS) {
        self.get_mut().dmFields.0 |= field.0;
    }

    fn unmark(&mut self, field: DEVMODE_FIELD_FLAGS) {
        self.get_mut().dmFields.0 &= !field.0;
    }

    fn paper(&self) -> &DEVMODEW_0_0 {
        unsafe { &self.get_ref().Anonymous1.Anonymous1 }
    }

    fn paper_mut(&mut self) -> &mut DEVMODEW_0_0 {
        unsafe { &mut self.get_mut().Anonymous1.Anonymous1 }
    }

    pub fn is_landscape(&self) -> bool {
        self.has(DM_ORIENTATION) && self.paper().dmOrientation == 2
    }

    pub fn paper_id(&self) -> String {
        (self.paper().dmPaperSize as u16).to_string()
    }

    pub fn copies(&self) -> u32 {
        if self.has(DM_COPIES) { self.paper().dmCopies.max(1) as u32 } else { 1 }
    }

    pub fn set_copies(&mut self, n: u32) {
        self.paper_mut().dmCopies = n as i16;
        self.mark(DM_COPIES);
    }

    pub fn uses_system_color(&self) -> bool {
        self.has(DM_ICMMETHOD) && self.get_ref().dmICMMethod == DMICMMETHOD_SYSTEM
    }

    /// The current choice for a standard feature.
    pub fn get(&self, feature: &str) -> Option<String> {
        let d = self.get_ref();
        Some(match feature {
            f::COLOR if self.has(DM_COLOR) => {
                if d.dmColor == DMCOLOR_MONOCHROME { f::COLOR_OFF } else { f::COLOR_ON }.into()
            }
            f::DUPLEX if self.has(DM_DUPLEX) => match d.dmDuplex {
                DMDUP_VERTICAL => f::LONG_EDGE.into(),
                DMDUP_HORIZONTAL => f::SHORT_EDGE.into(),
                _ => f::ONE_SIDED.into(),
            },
            f::TRAY if self.has(DM_DEFAULTSOURCE) => (self.paper().dmDefaultSource as u16).to_string(),
            f::MEDIA_TYPE if self.has(DM_MEDIATYPE) => d.dmMediaType.to_string(),
            f::RESOLUTION if self.has(DM_PRINTQUALITY) && self.paper().dmPrintQuality > 0 => {
                let x = self.paper().dmPrintQuality;
                let y = if self.has(DM_YRESOLUTION) && d.dmYResolution > 0 { d.dmYResolution } else { x };
                format!("{x}x{y}")
            }
            f::COLLATE if self.has(DM_COLLATE) => if d.dmCollate.0 == 1 { "on" } else { "off" }.into(),
            _ => return None,
        })
    }

    /// Changes a standard feature. `None` if it is not one or makes no sense.
    pub fn set(&mut self, feature: &str, value: &str) -> Option<()> {
        let field = match feature {
            f::COLOR => {
                self.get_mut().dmColor = if value == f::COLOR_OFF { DMCOLOR_MONOCHROME } else { DMCOLOR_COLOR };
                DM_COLOR
            }
            f::DUPLEX => {
                self.get_mut().dmDuplex = match value {
                    f::LONG_EDGE => DMDUP_VERTICAL,
                    f::SHORT_EDGE => DMDUP_HORIZONTAL,
                    _ => DMDUP_SIMPLEX,
                };
                DM_DUPLEX
            }
            f::TRAY => {
                self.paper_mut().dmDefaultSource = value.parse::<u16>().ok()? as i16;
                DM_DEFAULTSOURCE
            }
            f::MEDIA_TYPE => {
                self.get_mut().dmMediaType = value.parse().ok()?;
                DM_MEDIATYPE
            }
            f::RESOLUTION => {
                let (x, y) = value.split_once('x')?;
                self.paper_mut().dmPrintQuality = x.parse().ok()?;
                self.get_mut().dmYResolution = y.parse().ok()?;
                self.mark(DM_YRESOLUTION);
                DM_PRINTQUALITY
            }
            f::COLLATE => {
                self.get_mut().dmCollate = DEVMODE_COLLATE((value == "on") as i16);
                DM_COLLATE
            }
            _ => return None,
        };
        self.mark(field);
        Some(())
    }

    /// Picks one of the driver's papers.
    pub fn set_paper(&mut self, id: u16) {
        self.unmark(DM_PAPERLENGTH);
        self.unmark(DM_PAPERWIDTH);
        self.unmark(DM_FORMNAME);
        self.paper_mut().dmPaperSize = id as i16;
        self.mark(DM_PAPERSIZE);
    }

    /// Asks for a size of its own, in micrometres. DEVMODE cannot express
    /// more than 3.2 metres.
    pub fn set_custom_paper(&mut self, w_um: u32, h_um: u32) -> bool {
        let tenths = |um: u32| i16::try_from((um + 50) / 100).ok();
        let (Some(w), Some(h)) = (tenths(w_um), tenths(h_um)) else {
            return false;
        };
        self.set_paper(DMPAPER_USER as u16);
        self.paper_mut().dmPaperWidth = w;
        self.paper_mut().dmPaperLength = h;
        self.mark(DM_PAPERWIDTH);
        self.mark(DM_PAPERLENGTH);
        true
    }

    pub fn set_form_name(&mut self, name: &str) {
        let d = self.get_mut();
        d.dmFormName = [0; 32];
        for (to, c) in d.dmFormName[..31].iter_mut().zip(name.encode_utf16()) {
            *to = c;
        }
        self.mark(DM_FORMNAME);
    }
}
