//! The photo "stage": shows one photo, zoomed to a box, with circles and an
//! optional spotlight. `state_at` works out what should be on screen at a
//! given moment of the recording from the story's cues.

use crate::{Cue, CueKind, Photo};
use dioxus::prelude::*;

#[derive(Clone, PartialEq, Debug)]
pub struct StageState {
    pub photo: usize,
    /// Visible box, in percent of the photo: (x, y, w, h).
    pub view: (f64, f64, f64, f64),
    pub circles: Vec<Cue>,
    /// Index into `circles` of the one to spotlight.
    pub spotlight: Option<usize>,
}

impl Default for StageState {
    fn default() -> Self {
        Self { photo: 0, view: (0.0, 0.0, 100.0, 100.0), circles: vec![], spotlight: None }
    }
}

/// Replay every cue up to time `t` (cues must be sorted by time).
pub fn state_at(cues: &[Cue], t: f64, photo_count: usize) -> StageState {
    let mut st = StageState::default();
    for c in cues.iter().filter(|c| c.at <= t) {
        let photo = c.photo.min(photo_count.saturating_sub(1));
        if photo != st.photo {
            // New photo: start fresh.
            st = StageState { photo, ..StageState::default() };
        }
        match c.kind {
            CueKind::Full => {
                st.view = (0.0, 0.0, 100.0, 100.0);
                st.circles.clear();
                st.spotlight = None;
            }
            CueKind::Zoom => st.view = (c.x, c.y, c.w, c.h),
            CueKind::Circle => {
                st.circles.push(c.clone());
                st.spotlight = if c.spotlight { Some(st.circles.len() - 1) } else { None };
            }
        }
    }
    st
}

/// CSS transform that brings `view` to fill the stage, plus the zoom factor and
/// the part of the photo actually on screen (left, top, right, bottom in percent).
fn zoom_transform(view: (f64, f64, f64, f64)) -> (String, f64, (f64, f64, f64, f64)) {
    let (x, y, w, h) = view;
    let s = (100.0 / w.max(1.0)).min(100.0 / h.max(1.0)).clamp(1.0, 5.0);
    let clamp = |v: f64| v.clamp(100.0 - 100.0 * s, 0.0);
    let tx = clamp(50.0 - (x + w / 2.0) * s);
    let ty = clamp(50.0 - (y + h / 2.0) * s);
    let visible = (-tx / s, -ty / s, (100.0 - tx) / s, (100.0 - ty) / s);
    (format!("translate({tx:.3}%, {ty:.3}%) scale({s:.4})"), s, visible)
}

#[component]
pub fn PhotoStage(photo: Photo, state: StageState, uid: String) -> Element {
    let (transform, scale, (vl, _vt, vr, vb)) = zoom_transform(state.view);
    // Keep name labels on screen: below the circle if there's room, otherwise inside its bottom edge.
    let label_pos = |c: &Cue| {
        let margin = 8.0 / scale;
        let left = (c.x + c.w / 2.0).clamp(vl + 2.0 * margin, vr - 2.0 * margin);
        let top = (c.y + c.h).min(vb - margin);
        (left, top)
    };
    let aspect = if photo.aspect > 0.0 { photo.aspect } else { 4.0 / 3.0 };
    let spot = state.spotlight.and_then(|i| state.circles.get(i)).cloned();
    let mask_id = format!("spot-{uid}");
    rsx! {
        div { class: "stage", style: "--ar: {aspect};",
            div { class: "zoomer", style: "transform: {transform}; --z: {scale};",
                img { src: "{photo.url}", alt: "{photo.caption}", draggable: "false" }
                svg {
                    class: "marks",
                    view_box: "0 0 100 100",
                    preserve_aspect_ratio: "none",
                    defs {
                        mask { id: "{mask_id}",
                            rect { x: "0", y: "0", width: "100", height: "100", fill: "white" }
                            if let Some(c) = &spot {
                                ellipse {
                                    cx: "{c.x + c.w / 2.0}", cy: "{c.y + c.h / 2.0}",
                                    rx: "{c.w / 2.0 * 1.15}", ry: "{c.h / 2.0 * 1.15}",
                                    fill: "black",
                                }
                            }
                        }
                    }
                    rect {
                        class: if spot.is_some() { "spot on" } else { "spot" },
                        x: "0", y: "0", width: "100", height: "100",
                        mask: "url(#{mask_id})",
                    }
                    for c in state.circles.iter() {
                        ellipse {
                            key: "{c.id}",
                            class: "ring",
                            "pathLength": "100",
                            cx: "{c.x + c.w / 2.0}", cy: "{c.y + c.h / 2.0}",
                            rx: "{c.w / 2.0}", ry: "{c.h / 2.0}",
                        }
                    }
                }
                for c in state.circles.iter().filter(|c| !c.label.is_empty()) {
                    {
                        let (left, top) = label_pos(c);
                        rsx! {
                            div {
                                key: "l{c.id}",
                                class: "ring-label",
                                style: "left: {left:.2}%; top: {top:.2}%;",
                                "{c.label}"
                            }
                        }
                    }
                }
            }
        }
    }
}
