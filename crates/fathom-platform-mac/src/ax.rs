//! Accessibility (AXUIElement) wrapper. Every `unsafe` block is a call into a C API whose
//! only precondition is a valid out-pointer or a live element; the wrapper owns the
//! elements through `CFRetained`, so they cannot dangle.

use crate::types::*;
use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType, CGPoint, CGSize};
use std::ffi::c_void;
use std::ptr::NonNull;

pub fn is_trusted() -> bool {
    // SAFETY: plain C call, no arguments.
    unsafe { AXIsProcessTrusted() }
}

#[derive(Clone)]
pub struct Element(pub CFRetained<AXUIElement>);

// SAFETY: AXUIElementRef is a CF object that Apple documents as usable from any thread
// (calls are synchronous IPC to the target app). We never mutate it locally.
unsafe impl Send for Element {}
unsafe impl Sync for Element {}

fn s(name: &str) -> CFRetained<CFString> {
    CFString::from_str(name)
}

fn check(e: AXError, what: &str) -> Result<()> {
    if e == AXError::Success {
        Ok(())
    } else if e == AXError::APIDisabled {
        Err(Error::AccessibilityNotTrusted)
    } else if e == AXError::ActionUnsupported || e == AXError::AttributeUnsupported {
        Err(Error::Unsupported(format!("{what} (AXError {})", e.0)))
    } else {
        Err(Error::Os(format!("{what} failed (AXError {})", e.0)))
    }
}

impl Element {
    pub fn app(pid: i32) -> Self {
        // SAFETY: any pid is accepted; a dead pid just yields an element whose calls fail.
        let el = unsafe { AXUIElement::new_application(pid) };
        // Do not let a hung app block the agent loop.
        unsafe { el.set_messaging_timeout(1.0) };
        Element(el)
    }

    fn raw(&self, attr: &str) -> Option<CFRetained<CFType>> {
        let mut out: *const CFType = std::ptr::null();
        // SAFETY: `out` is a valid out-pointer; on success it holds a +1 retained CFType.
        let err = unsafe {
            self.0
                .copy_attribute_value(&s(attr), NonNull::from(&mut out))
        };
        if err != AXError::Success || out.is_null() {
            return None;
        }
        // SAFETY: Copy* functions return an owned (+1) reference, non-null checked above.
        Some(unsafe { CFRetained::from_raw(NonNull::new_unchecked(out as *mut CFType)) })
    }

    pub fn string(&self, attr: &str) -> Option<String> {
        self.raw(attr)?
            .downcast_ref::<CFString>()
            .map(|v| v.to_string())
    }

    pub fn bool(&self, attr: &str) -> Option<bool> {
        self.raw(attr)?
            .downcast_ref::<CFBoolean>()
            .map(|b| b.as_bool())
    }

    fn ax_value<T: Default>(&self, attr: &str, ty: AXValueType) -> Option<T> {
        let raw = self.raw(attr)?;
        let v = raw.downcast_ref::<AXValue>()?;
        let mut out = T::default();
        // SAFETY: `out` is a valid, correctly typed destination for `ty` (CGPoint/CGSize).
        let ok = unsafe { v.value(ty, NonNull::from(&mut out).cast::<c_void>()) };
        ok.then_some(out)
    }

    pub fn bounds(&self) -> Option<Rect> {
        let p: CGPoint = self.ax_value("AXPosition", AXValueType::CGPoint)?;
        let z: CGSize = self.ax_value("AXSize", AXValueType::CGSize)?;
        Some(Rect {
            x: p.x,
            y: p.y,
            w: z.width,
            h: z.height,
        })
    }

    pub fn children(&self) -> Vec<Element> {
        let Some(raw) = self.raw("AXChildren") else {
            return vec![];
        };
        let Some(arr) = raw.downcast_ref::<CFArray>() else {
            return vec![];
        };
        let mut v = Vec::with_capacity(arr.len());
        for i in 0..arr.len() {
            // SAFETY: index in range; AXChildren holds AXUIElementRef items. We retain
            // via `retain` before the array is dropped.
            let p = unsafe { arr.value_at_index(i as isize) } as *const AXUIElement;
            if let Some(nn) = NonNull::new(p as *mut AXUIElement) {
                // SAFETY: `nn` points at a live element owned by the array; retain it.
                v.push(Element(unsafe { CFRetained::retain(nn) }));
            }
        }
        v
    }

    pub fn windows(&self) -> Vec<Element> {
        let Some(raw) = self.raw("AXWindows") else {
            return vec![];
        };
        let Some(arr) = raw.downcast_ref::<CFArray>() else {
            return vec![];
        };
        (0..arr.len())
            .filter_map(|i| {
                // SAFETY: as in `children`.
                let p = unsafe { arr.value_at_index(i as isize) } as *mut AXUIElement;
                NonNull::new(p).map(|nn| Element(unsafe { CFRetained::retain(nn) }))
            })
            .collect()
    }

    pub fn action_names(&self) -> Vec<String> {
        let mut out: *const CFArray = std::ptr::null();
        // SAFETY: valid out-pointer; result is +1 retained when non-null.
        let err = unsafe { self.0.copy_action_names(NonNull::from(&mut out)) };
        if err != AXError::Success || out.is_null() {
            return vec![];
        }
        // SAFETY: owned (+1) reference, null-checked.
        let arr = unsafe { CFRetained::from_raw(NonNull::new_unchecked(out as *mut CFArray)) };
        (0..arr.len())
            .filter_map(|i| {
                // SAFETY: items are CFStrings per the AX docs.
                let p = unsafe { arr.value_at_index(i as isize) } as *const CFString;
                unsafe { p.as_ref() }.map(|c| c.to_string())
            })
            .collect()
    }

    pub fn perform(&self, action: &str) -> Result<()> {
        // SAFETY: element is live; action is a valid CFString.
        check(unsafe { self.0.perform_action(&s(action)) }, action)
    }

    pub fn set_string(&self, attr: &str, text: &str) -> Result<()> {
        let v = s(text);
        // SAFETY: element live; CFString upcasts to CFType.
        check(unsafe { self.0.set_attribute_value(&s(attr), &v) }, attr)
    }

    pub fn set_bool(&self, attr: &str, on: bool) -> Result<()> {
        let v = if on {
            CFBoolean::new(true)
        } else {
            CFBoolean::new(false)
        };
        // SAFETY: as above.
        check(unsafe { self.0.set_attribute_value(&s(attr), v) }, attr)
    }

    fn set_ax_value<T>(&self, attr: &str, ty: AXValueType, mut v: T) -> Result<()> {
        // SAFETY: `v` is a valid T matching `ty` for the duration of the call.
        let val = unsafe { AXValue::new(ty, NonNull::from(&mut v).cast::<c_void>()) }
            .ok_or_else(|| Error::Os("AXValueCreate failed".into()))?;
        // SAFETY: element live; AXValue is a CFType.
        check(unsafe { self.0.set_attribute_value(&s(attr), &val) }, attr)
    }

    pub fn set_position(&self, x: f64, y: f64) -> Result<()> {
        self.set_ax_value("AXPosition", AXValueType::CGPoint, CGPoint { x, y })
    }
    pub fn set_size(&self, w: f64, h: f64) -> Result<()> {
        self.set_ax_value(
            "AXSize",
            AXValueType::CGSize,
            CGSize {
                width: w,
                height: h,
            },
        )
    }

    pub fn raw_focused_window_bounds(&self) -> Option<Rect> {
        let w = self.raw("AXFocusedWindow")?;
        let el = w.downcast_ref::<AXUIElement>()?;
        // SAFETY: borrowed from `w`, retained before use.
        Element(unsafe { CFRetained::retain(NonNull::from(el)) }).bounds()
    }
}

/// Role string -> short Fathom role. Unknown roles keep their AX name.
pub fn role_name(ax_role: &str) -> String {
    match ax_role {
        "AXButton" => "button",
        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox" => "textbox",
        "AXSecureTextField" => "securetextbox",
        "AXCheckBox" => "checkbox",
        "AXRadioButton" => "radio",
        "AXMenuItem" | "AXMenuBarItem" => "menuitem",
        "AXLink" => "link",
        "AXStaticText" => "text",
        "AXWindow" => "window",
        "AXScrollArea" => "scroll",
        "AXTabGroup" => "tabs",
        "AXPopUpButton" | "AXMenuButton" => "dropdown",
        other => return other.trim_start_matches("AX").to_lowercase(),
    }
    .to_string()
}

/// Build the UI tree for one app/window, assigning `ref_id`s and keeping the live elements
/// so `act` can find them again. Depth and node count are capped to keep the model's
/// context small (PLAN.md section 9: outline, not screenshot).
pub fn build_tree(
    root: &Element,
    next_id: &mut u32,
    elements: &mut Vec<(u32, Element)>,
    budget: &mut usize,
    depth: usize,
) -> Option<UiNode> {
    if *budget == 0 || depth > 12 {
        return None;
    }
    *budget -= 1;
    let role_raw = root.string("AXRole").unwrap_or_default();
    let subrole = root.string("AXSubrole").unwrap_or_default();
    let secure = role_raw == "AXSecureTextField" || subrole == "AXSecureTextField";
    let name = root
        .string("AXTitle")
        .filter(|t| !t.is_empty())
        .or_else(|| root.string("AXDescription").filter(|t| !t.is_empty()))
        .or_else(|| root.string("AXHelp").filter(|t| !t.is_empty()))
        .unwrap_or_default();
    let actions = root.action_names();
    let mut patterns = vec![];
    if actions.iter().any(|a| a == "AXPress") {
        patterns.push(if role_raw == "AXCheckBox" || role_raw == "AXRadioButton" {
            Pattern::Toggle
        } else {
            Pattern::Invoke
        });
    }
    if !secure
        && root.string("AXValue").is_some()
        && matches!(
            role_raw.as_str(),
            "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox"
        )
    {
        patterns.push(Pattern::Value);
    }
    if actions.iter().any(|a| a == "AXScrollToVisible") {
        patterns.push(Pattern::ScrollIntoView);
    }
    let id = *next_id;
    *next_id += 1;
    elements.push((id, root.clone()));
    let mut kids = vec![];
    for c in root.children() {
        if let Some(n) = build_tree(&c, next_id, elements, budget, depth + 1) {
            kids.push(n);
        }
    }
    Some(UiNode {
        ref_id: id,
        role: role_name(&role_raw),
        name,
        // Never leak a secure field's value into the model context.
        value: if secure { None } else { root.string("AXValue") },
        bounds: root.bounds(),
        enabled: root.bool("AXEnabled").unwrap_or(true),
        secure,
        patterns,
        children: kids,
    })
}
