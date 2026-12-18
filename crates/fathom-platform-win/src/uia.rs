//! UI Automation tree. New code (the reference repos have no UIA).
//!
//! Speed: one cached subtree request per window instead of one cross-process
//! call per property per element.

use fathom_core::{Bounds, ObserveRequest, Pattern, UiNode, UiTree, WalkState, WindowInfo};
use std::time::Duration;
use uiautomation::{
    UIAutomation, UIElement,
    core::UICacheRequest,
    types::{ControlType, ElementMode, Handle, TreeScope, UIProperty},
};

type Res<T> = Result<T, uiautomation::Error>;

const PATTERN_PROPS: &[(UIProperty, Pattern)] = &[
    (UIProperty::IsInvokePatternAvailable, Pattern::Invoke),
    (UIProperty::IsValuePatternAvailable, Pattern::Value),
    (UIProperty::IsTogglePatternAvailable, Pattern::Toggle),
    (
        UIProperty::IsScrollItemPatternAvailable,
        Pattern::ScrollItem,
    ),
    (UIProperty::IsScrollPatternAvailable, Pattern::Scroll),
    (
        UIProperty::IsSelectionItemPatternAvailable,
        Pattern::SelectionItem,
    ),
    (
        UIProperty::IsExpandCollapsePatternAvailable,
        Pattern::ExpandCollapse,
    ),
    (
        UIProperty::IsRangeValuePatternAvailable,
        Pattern::RangeValue,
    ),
    (UIProperty::IsTextPatternAvailable, Pattern::Text),
];

fn cache_request(auto: &UIAutomation) -> Res<UICacheRequest> {
    let req = auto.create_cache_request()?;
    // Full keeps live element references so actions can use patterns later.
    req.set_element_mode(ElementMode::Full)?;
    req.set_tree_scope(TreeScope::Subtree)?;
    req.set_tree_filter(auto.create_true_condition()?)?;
    for p in [
        UIProperty::Name,
        UIProperty::ControlType,
        UIProperty::BoundingRectangle,
        UIProperty::IsEnabled,
        UIProperty::IsOffscreen,
        UIProperty::ValueValue,
    ] {
        req.add_property(p)?;
    }
    for (p, _) in PATTERN_PROPS {
        req.add_property(*p)?;
    }
    Ok(req)
}

/// A walked tree plus the live elements behind it (index = ref_id - 1).
pub(crate) struct Walked {
    pub tree: UiTree,
    pub elements: Vec<UIElement>,
    pub auto: UIAutomation,
}

pub(crate) fn walk(w: &WindowInfo, req: &ObserveRequest) -> Res<Walked> {
    let auto = UIAutomation::new()?;
    let cache = cache_request(&auto)?;
    let hwnd = Handle::from(w.id as isize);
    let root = auto.element_from_handle_build_cache(hwnd, &cache)?;
    let mut state = WalkState::new(
        req.depth,
        req.max_nodes,
        Duration::from_millis(req.time_budget_ms),
    );
    let mut next_id = 1u32;
    let mut elements = Vec::new();
    let node =
        convert(&root, 0, &mut state, &mut next_id, &mut elements).unwrap_or_else(|| UiNode {
            ref_id: 1,
            role: "Window".into(),
            name: w.title.clone(),
            value: None,
            bounds: w.bounds,
            enabled: true,
            patterns: vec![],
            children: vec![],
        });
    let node_count = node.count();
    Ok(Walked {
        tree: UiTree {
            window_id: w.id,
            window_title: w.title.clone(),
            root: node,
            node_count,
            truncated: state.truncated,
            note: state.reason.map(|r| format!("truncated: {r}")),
        },
        elements,
        auto,
    })
}

fn convert(
    el: &UIElement,
    depth: usize,
    st: &mut WalkState,
    next: &mut u32,
    live: &mut Vec<UIElement>,
) -> Option<UiNode> {
    if !st.admit(depth) {
        return None;
    }
    let ref_id = *next;
    *next += 1;
    live.push(el.clone());
    let role = el
        .get_cached_control_type()
        .map(role_name)
        .unwrap_or_else(|_| "Unknown".into());
    let name = el.get_cached_name().unwrap_or_default();
    let bounds = el
        .get_cached_bounding_rectangle()
        .map(|r| Bounds {
            x: r.get_left(),
            y: r.get_top(),
            width: (r.get_right() - r.get_left()).max(0) as u32,
            height: (r.get_bottom() - r.get_top()).max(0) as u32,
        })
        .unwrap_or_default();
    let enabled = el.is_cached_enabled().unwrap_or(true);
    let patterns = PATTERN_PROPS
        .iter()
        .filter(|(p, _)| {
            el.get_cached_property_value(*p)
                .ok()
                .and_then(|v| v.try_into().ok())
                .unwrap_or(false)
        })
        .map(|(_, pat)| *pat)
        .collect::<Vec<_>>();
    let value = if patterns.contains(&Pattern::Value) {
        el.get_cached_property_value(UIProperty::ValueValue)
            .ok()
            .and_then(|v| v.get_string().ok())
            .filter(|s| !s.is_empty())
    } else {
        None
    };
    let mut children = Vec::new();
    if let Ok(kids) = el.get_cached_children() {
        for k in &kids {
            match convert(k, depth + 1, st, next, live) {
                Some(n) => children.push(n),
                // Any limit (depth, nodes, time) ends this level: later siblings hit it too.
                None => break,
            }
        }
    }
    Some(UiNode {
        ref_id,
        role,
        name,
        value,
        bounds,
        enabled,
        patterns,
        children,
    })
}

fn role_name(c: ControlType) -> String {
    format!("{c:?}")
}
