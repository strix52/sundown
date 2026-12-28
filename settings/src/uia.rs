//! Describes the window to screen readers: UI Automation providers for the
//! controls and the texts. They read a copy of the page, because Windows calls
//! them on threads of its own. Nothing here runs until a program asks.

// The names of the constants come from Windows.
#![allow(non_upper_case_globals)]

use std::sync::{Arc, Mutex, OnceLock};

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::System::Com::SAFEARRAY;
use windows::Win32::System::Ole::{SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement};
use windows::Win32::System::Variant::{VARIANT, VT_I4};
use windows::Win32::UI::Accessibility::*;
use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};
use windows::core::{BOOL, ComObject, Error, IUnknown, Interface as _, Result, implement};

use crate::geometry::Rect;

/// From a screen reader to the window. The number of the control is in `WPARAM`.
pub const WM_ACTIVATE_CONTROL: u32 = WM_APP + 1;
pub const WM_FOCUS_CONTROL: u32 = WM_APP + 2;
pub const WM_DESCRIBE: u32 = WM_APP + 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Text,
    Button,
    Switch(bool),
    /// A video. True for the one that is the wallpaper.
    Clip(bool),
    MenuItem,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Node {
    /// Stays with the same control, and never moves to another one.
    pub number: i32,
    pub role: Role,
    pub name: String,
    /// In pixels of the window.
    pub rect: Rect,
    pub enabled: bool,
    pub visible: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub focus: Option<i32>,
    pub error: Option<String>,
    /// The size of the window in pixels.
    pub size: (f32, f32),
}

static TREE: OnceLock<Arc<Mutex<Tree>>> = OnceLock::new();

/// True once a program has asked for the providers.
pub fn wanted() -> bool {
    TREE.get().is_some()
}

pub fn answer(hwnd: HWND, wparam: WPARAM, lparam: LPARAM) -> Option<LRESULT> {
    // Only the lower half counts.
    if lparam.0 as i32 != UiaRootObjectId {
        return None;
    }
    let new = !wanted();
    TREE.get_or_init(Arc::default);
    if new && let Some(tree) = crate::window::with(|app| app.describe()) {
        update(hwnd, tree);
    }
    let root: IRawElementProviderSimple = provider(hwnd, None);
    Some(unsafe { UiaReturnRawElementProvider(hwnd, wparam, lparam, &root) })
}

/// Replaces the tree and tells listeners what changed.
pub fn update(hwnd: HWND, tree: Tree) {
    let Some(shared) = TREE.get() else { return };
    let old = std::mem::replace(&mut *shared.lock().unwrap(), tree.clone());
    if old == tree || !unsafe { UiaClientsAreListening() }.as_bool() {
        return;
    }
    let same_nodes = old
        .nodes
        .iter()
        .map(|node| node.number)
        .eq(tree.nodes.iter().map(|node| node.number));
    unsafe {
        if !same_nodes {
            let root = provider(hwnd, None);
            let kind = StructureChangeType_ChildrenInvalidated;
            let _ = UiaRaiseStructureChangedEvent(&root, kind, std::ptr::null_mut(), 0);
        } else {
            for (before, node) in old.nodes.iter().zip(&tree.nodes) {
                if before.role != node.role
                    && let (Some(from), Some(to)) = (state(before.role), state(node.role))
                {
                    let _ = UiaRaiseAutomationPropertyChangedEvent(
                        &provider(hwnd, Some(node.number)),
                        UIA_ToggleToggleStatePropertyId,
                        &VARIANT::from(from.0),
                        &VARIANT::from(to.0),
                    );
                }
            }
        }
        if let Some(focus) = tree.focus
            && old.focus != tree.focus
        {
            let element = provider(hwnd, Some(focus));
            let _ = UiaRaiseAutomationEvent(&element, UIA_AutomationFocusChangedEventId);
        }
        if let Some(error) = &tree.error
            && old.error != tree.error
        {
            let _ = UiaRaiseNotificationEvent(
                &provider(hwnd, None),
                NotificationKind_ActionAborted,
                NotificationProcessing_ImportantMostRecent,
                &error.as_str().into(),
                &"error".into(),
            );
        }
    }
}

fn state(role: Role) -> Option<ToggleState> {
    match role {
        Role::Switch(true) => Some(ToggleState_On),
        Role::Switch(false) => Some(ToggleState_Off),
        _ => None,
    }
}

fn provider(hwnd: HWND, number: Option<i32>) -> IRawElementProviderSimple {
    element(hwnd, number).into_interface()
}

fn element(hwnd: HWND, number: Option<i32>) -> ComObject<Element> {
    let hwnd = hwnd.0 as isize;
    ComObject::new(Element { hwnd, number })
}

fn gone() -> Error {
    Error::from_hresult(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
}

/// The window itself, or the control with this number.
#[implement(
    IRawElementProviderSimple,
    IRawElementProviderFragment,
    IRawElementProviderFragmentRoot,
    IInvokeProvider,
    IToggleProvider,
    ISelectionItemProvider
)]
struct Element {
    hwnd: isize,
    number: Option<i32>,
}

impl Element {
    fn hwnd(&self) -> HWND {
        HWND(self.hwnd as *mut _)
    }

    fn tree(&self) -> Tree {
        let tree = TREE.get().map(|tree| tree.lock().unwrap().clone());
        tree.unwrap_or_default()
    }

    fn node(&self) -> Result<Node> {
        TREE.get()
            .and_then(|tree| {
                tree.lock()
                    .unwrap()
                    .nodes
                    .iter()
                    .find(|node| Some(node.number) == self.number)
                    .cloned()
            })
            .ok_or_else(gone)
    }

    fn fragment(&self, number: Option<i32>) -> IRawElementProviderFragment {
        element(self.hwnd(), number).into_interface()
    }

    fn origin(&self) -> POINT {
        let mut point = POINT::default();
        let _ = unsafe { ClientToScreen(self.hwnd(), &mut point) };
        point
    }

    fn post(&self, message: u32) -> Result<()> {
        let node = self.node()?;
        if !node.enabled {
            let disabled = windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32);
            return Err(Error::from_hresult(disabled));
        }
        let number = WPARAM(node.number as usize);
        unsafe { PostMessageW(Some(self.hwnd()), message, number, LPARAM(0)) }
    }
}

impl IRawElementProviderSimple_Impl for Element_Impl {
    fn ProviderOptions(&self) -> Result<ProviderOptions> {
        Ok(ProviderOptions_ServerSideProvider)
    }

    fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
        let known = self.number.is_some()
            && match self.node()?.role {
                Role::Text => false,
                Role::Button | Role::MenuItem => pattern == UIA_InvokePatternId,
                Role::Switch(_) => pattern == UIA_TogglePatternId,
                Role::Clip(_) => {
                    pattern == UIA_InvokePatternId || pattern == UIA_SelectionItemPatternId
                }
            };
        if known {
            element(self.hwnd(), self.number)
                .into_interface::<IRawElementProviderSimple>()
                .cast()
        } else {
            // No provider and no error.
            Err(Error::empty())
        }
    }

    fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
        // For the window itself, Windows knows the rest.
        if self.number.is_none() {
            return Ok(match property {
                UIA_NamePropertyId => "Sundown settings".into(),
                UIA_ControlTypePropertyId => UIA_WindowControlTypeId.0.into(),
                _ => VARIANT::default(),
            });
        }
        let node = self.node()?;
        let is_text = node.role == Role::Text;
        Ok(match property {
            UIA_NamePropertyId => node.name.as_str().into(),
            UIA_ControlTypePropertyId => match node.role {
                Role::Text => UIA_TextControlTypeId,
                Role::Button | Role::Switch(_) => UIA_ButtonControlTypeId,
                Role::Clip(_) => UIA_ListItemControlTypeId,
                Role::MenuItem => UIA_MenuItemControlTypeId,
            }
            .0
            .into(),
            UIA_IsEnabledPropertyId => node.enabled.into(),
            UIA_IsKeyboardFocusablePropertyId => (node.enabled && !is_text).into(),
            UIA_HasKeyboardFocusPropertyId => (self.tree().focus == self.number).into(),
            UIA_IsOffscreenPropertyId => (!node.visible).into(),
            UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => true.into(),
            UIA_AutomationIdPropertyId => node.number.to_string().as_str().into(),
            _ => VARIANT::default(),
        })
    }

    fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
        match self.number {
            None => unsafe { UiaHostProviderFromHwnd(self.hwnd()) },
            Some(_) => Err(Error::empty()),
        }
    }
}

impl IRawElementProviderFragment_Impl for Element_Impl {
    fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
        let nodes = self.tree().nodes;
        let at = nodes
            .iter()
            .position(|node| Some(node.number) == self.number);
        let to = match (direction, at) {
            (NavigateDirection_Parent, Some(_)) => return Ok(self.fragment(None)),
            (NavigateDirection_FirstChild, None) => nodes.first(),
            (NavigateDirection_LastChild, None) => nodes.last(),
            (NavigateDirection_NextSibling, Some(at)) => nodes.get(at + 1),
            (NavigateDirection_PreviousSibling, Some(at)) if at > 0 => nodes.get(at - 1),
            _ => None,
        };
        let to = to.filter(|_| at.is_some() == self.number.is_some());
        let to = to.ok_or_else(Error::empty)?;
        Ok(self.fragment(Some(to.number)))
    }

    fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
        let Some(number) = self.number else {
            return Ok(std::ptr::null_mut());
        };
        unsafe {
            let array = SafeArrayCreateVector(VT_I4, 0, 2);
            if array.is_null() {
                return Err(Error::from_hresult(
                    windows::Win32::Foundation::E_OUTOFMEMORY,
                ));
            }
            for (index, part) in [UiaAppendRuntimeId as i32, number].iter().enumerate() {
                if let Err(error) =
                    SafeArrayPutElement(array, &(index as i32), (&raw const *part).cast())
                {
                    let _ = SafeArrayDestroy(array);
                    return Err(error);
                }
            }
            Ok(array)
        }
    }

    fn BoundingRectangle(&self) -> Result<UiaRect> {
        let origin = self.origin();
        let rect = match self.number {
            None => {
                let (width, height) = self.tree().size;
                Rect::new(0., 0., width, height)
            }
            Some(_) => self.node()?.rect,
        };
        Ok(UiaRect {
            left: f64::from(origin.x) + f64::from(rect.x),
            top: f64::from(origin.y) + f64::from(rect.y),
            width: rect.w.into(),
            height: rect.h.into(),
        })
    }

    fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
        Ok(std::ptr::null_mut())
    }

    fn SetFocus(&self) -> Result<()> {
        match self.number {
            Some(_) => self.post(WM_FOCUS_CONTROL),
            None => Ok(()),
        }
    }

    fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
        Ok(element(self.hwnd(), None).into_interface())
    }
}

impl IRawElementProviderFragmentRoot_Impl for Element_Impl {
    fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
        let origin = self.origin();
        let x = (x - f64::from(origin.x)) as f32;
        let y = (y - f64::from(origin.y)) as f32;
        let nodes = self.tree().nodes;
        // An open menu comes last and lies on top.
        let node = nodes
            .iter()
            .rfind(|node| node.visible && node.rect.contains(x, y));
        Ok(self.fragment(node.map(|node| node.number)))
    }

    fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
        let focus = self.tree().focus.ok_or_else(Error::empty)?;
        Ok(self.fragment(Some(focus)))
    }
}

impl IInvokeProvider_Impl for Element_Impl {
    fn Invoke(&self) -> Result<()> {
        self.post(WM_ACTIVATE_CONTROL)
    }
}

impl IToggleProvider_Impl for Element_Impl {
    fn Toggle(&self) -> Result<()> {
        self.post(WM_ACTIVATE_CONTROL)
    }

    fn ToggleState(&self) -> Result<ToggleState> {
        Ok(state(self.node()?.role).unwrap_or(ToggleState_Indeterminate))
    }
}

impl ISelectionItemProvider_Impl for Element_Impl {
    fn Select(&self) -> Result<()> {
        self.post(WM_ACTIVATE_CONTROL)
    }

    fn AddToSelection(&self) -> Result<()> {
        self.post(WM_ACTIVATE_CONTROL)
    }

    fn RemoveFromSelection(&self) -> Result<()> {
        // One video is always the wallpaper.
        Err(Error::from_hresult(windows::core::HRESULT(
            UIA_E_INVALIDOPERATION as i32,
        )))
    }

    fn IsSelected(&self) -> Result<BOOL> {
        Ok((self.node()?.role == Role::Clip(true)).into())
    }

    fn SelectionContainer(&self) -> Result<IRawElementProviderSimple> {
        Err(Error::empty())
    }
}
