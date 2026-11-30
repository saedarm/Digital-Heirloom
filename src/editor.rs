//! Admin editor for one story: cut and clean up the audio, then place photo cues.

use crate::stage::{state_at, PhotoStage};
use crate::{follow_audio_time, Cue, CueKind, Photo, Route, Story};
use dioxus::prelude::*;
use serde::{Deserialize, Serialize};
use std::rc::Rc;

#[derive(Clone, PartialEq, Serialize, Deserialize, Default, Debug)]
pub struct StoryEdit {
    /// Cue times here are on the edited audio (what the family hears).
    pub story: Story,
    /// The unedited recording (all uploads joined).
    pub original_url: Option<String>,
    /// Length of the unedited recording, in seconds.
    pub duration: f64,
    /// Parts of the unedited recording to remove: (start, end) in seconds.
    pub cuts: Vec<(f64, f64)>,
    pub cleanup: bool,
    /// How many recordings have been uploaded for this story.
    pub recordings: usize,
}

/// A new cue. `at` is seconds into the edited audio.
#[derive(Clone, PartialEq, Serialize, Deserialize, Default, Debug)]
pub struct CueInput {
    pub at: f64,
    pub kind: CueKind,
    pub photo: usize,
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
    pub label: String,
    pub spotlight: bool,
}

#[server]
pub async fn get_story_edit(id: i64) -> Result<StoryEdit> {
    Ok(crate::server::story_edit(id)?)
}

#[server]
pub async fn save_story_audio(token: String, id: i64, cuts: Vec<(f64, f64)>, cleanup: bool) -> Result<StoryEdit> {
    crate::server::check_admin(&token)?;
    crate::server::save_audio(id, cuts, cleanup)?;
    Ok(crate::server::story_edit(id)?)
}

#[server]
pub async fn add_story_cue(token: String, id: i64, cue: CueInput) -> Result<StoryEdit> {
    crate::server::check_admin(&token)?;
    crate::server::add_cue(id, cue)?;
    Ok(crate::server::story_edit(id)?)
}

#[server]
pub async fn delete_story_cue(token: String, id: i64, cue_id: i64) -> Result<StoryEdit> {
    crate::server::check_admin(&token)?;
    crate::server::delete_cue(cue_id)?;
    Ok(crate::server::story_edit(id)?)
}

fn fmt_time(t: f64) -> String {
    let t = t.max(0.0);
    let m = (t / 60.0).floor();
    format!("{}:{:04.1}", m as i64, t - m * 60.0)
}

fn seek(dom_id: &str, t: f64, play: bool) {
    let js = format!(
        "const a=document.getElementById('{dom_id}');if(a){{a.currentTime={:.2};{}}}",
        t.max(0.0),
        if play { "a.play();" } else { "" }
    );
    document::eval(&js);
}

#[component]
pub fn StoryEditor(id: i64) -> Element {
    let initial = use_server_future(move || get_story_edit(id))?;
    let mut current = use_signal(|| None::<StoryEdit>);
    let mut token = use_signal(String::new);

    // Remember the admin token for this browser tab.
    use_effect(move || {
        spawn(async move {
            if let Ok(t) = document::eval("return sessionStorage.getItem('gs-admin')||'';").join::<String>().await {
                token.set(t);
            }
        });
    });

    let edit = match current() {
        Some(e) => e,
        None => match &*initial.read() {
            Some(Ok(e)) => e.clone(),
            Some(Err(e)) => return rsx! { div { class: "admin", p { "Couldn't load the story: {e}" } } },
            None => return rsx! { div { class: "admin", p { "Loading…" } } },
        },
    };

    rsx! {
        div { class: "admin editor",
            p { Link { to: Route::Admin {}, "← All stories" } }
            h1 { "{edit.story.title}" }
            label { class: "token",
                "Admin token "
                input {
                    r#type: "password",
                    value: "{token}",
                    oninput: move |e| {
                        token.set(e.value());
                        let js = format!("sessionStorage.setItem('gs-admin', {:?});", e.value());
                        document::eval(&js);
                    },
                }
            }
            AudioEditor { edit: edit.clone(), token, on_saved: move |e| current.set(Some(e)) }
            CueEditor { edit, token, on_saved: move |e| current.set(Some(e)) }
        }
    }
}

// ---------- 1. Audio ----------

#[component]
fn AudioEditor(edit: StoryEdit, token: Signal<String>, on_saved: EventHandler<StoryEdit>) -> Element {
    let id = edit.story.id;
    let mut cuts = use_signal(|| edit.cuts.clone());
    let mut cleanup = use_signal(|| edit.cleanup);
    let mut pending = use_signal(|| None::<f64>);
    let t = use_signal(|| 0.0f64);
    let mut status = use_signal(String::new);
    let mut busy = use_signal(|| false);

    let removed: f64 = cuts().iter().map(|(a, b)| (b - a).abs()).sum();

    rsx! {
        section {
            h2 { "1. Clean up the recording" }
            if let Some(url) = &edit.original_url {
                p { class: "muted",
                    "Play the original. Mark the start and end of anything to cut: your own questions, false starts, "
                    "a stutter that makes a sentence hard to follow. The original is never changed, so you can undo any cut."
                }
                audio {
                    id: "ed-orig",
                    controls: true,
                    preload: "metadata",
                    src: "{url}",
                    onmounted: move |_| follow_audio_time("ed-orig", t),
                }
                div { class: "cut-controls",
                    span { class: "clock", "{fmt_time(t())}" }
                    button { onclick: move |_| pending.set(Some(t())), "Cut starts here" }
                    button {
                        disabled: pending().is_none(),
                        onclick: move |_| {
                            if let Some(a) = pending() {
                                let b = t();
                                if (b - a).abs() > 0.05 {
                                    cuts.write().push((a.min(b), a.max(b)));
                                    cuts.write().sort_by(|x, y| x.0.total_cmp(&y.0));
                                }
                                pending.set(None);
                            }
                        },
                        "Cut ends here"
                    }
                    if let Some(a) = pending() {
                        span { class: "muted", "Cut starts at {fmt_time(a)}. Play to the end of the part to remove, then press “Cut ends here”." }
                    }
                }
                if !cuts().is_empty() {
                    table { class: "cut-list",
                        thead { tr { th { "Start (s)" } th { "End (s)" } th { "Length" } th {} } }
                        tbody {
                            for (i, (a, b)) in cuts().into_iter().enumerate() {
                                tr { key: "{i}-{a}-{b}",
                                    td {
                                        input {
                                            r#type: "number", step: "0.1", value: "{a:.1}",
                                            onchange: move |e| if let Ok(v) = e.value().parse::<f64>() { cuts.write()[i].0 = v; },
                                        }
                                    }
                                    td {
                                        input {
                                            r#type: "number", step: "0.1", value: "{b:.1}",
                                            onchange: move |e| if let Ok(v) = e.value().parse::<f64>() { cuts.write()[i].1 = v; },
                                        }
                                    }
                                    td { "{(b - a).abs():.1}s" }
                                    td {
                                        button { class: "small", onclick: move |_| seek("ed-orig", a - 1.5, true), "Hear it" }
                                        button { class: "small danger", onclick: move |_| { cuts.write().remove(i); }, "Remove" }
                                    }
                                }
                            }
                        }
                    }
                    p { class: "muted", "{cuts().len()} cut(s), {removed:.1}s removed from {fmt_time(edit.duration)}." }
                }
                label { class: "check",
                    input { r#type: "checkbox", checked: cleanup(), onchange: move |e| cleanup.set(e.checked()) }
                    " Clean up the sound: less hiss and hum, and an even volume"
                }
                div { class: "row",
                    button {
                        class: "primary",
                        disabled: busy(),
                        onclick: move |_| {
                            busy.set(true);
                            status.set("Saving… long recordings can take a minute.".into());
                            spawn(async move {
                                match save_story_audio(token(), id, cuts(), cleanup()).await {
                                    Ok(e) => {
                                        status.set("Saved. Listen to the result below.".into());
                                        on_saved.call(e);
                                    }
                                    Err(e) => status.set(format!("Couldn't save: {e}")),
                                }
                                busy.set(false);
                            });
                        },
                        if busy() { "Saving…" } else { "Save audio" }
                    }
                    span { class: "status", "{status}" }
                }
                if let Some(out) = &edit.story.audio_url {
                    p { class: "muted", "What the family hears:" }
                    audio { controls: true, preload: "metadata", src: "{out}" }
                }
            } else {
                p { "This story has no recording yet. Add one below." }
            }

            h3 { "Add another recording" }
            p { class: "muted",
                "Recorded a second session about the same story? It's added to the end of the original "
                "({edit.recordings} recording(s) so far). Your cuts and cues stay where they are."
            }
            form { class: "inline", action: "/upload/append/{id}", method: "post", enctype: "multipart/form-data",
                input { name: "audio", r#type: "file", accept: "audio/*", required: true }
                input { name: "token", r#type: "hidden", value: "{token}" }
                button { r#type: "submit", "Add to the end" }
            }
        }
    }
}

// ---------- 2. Cues ----------

#[component]
fn CueEditor(edit: StoryEdit, token: Signal<String>, on_saved: EventHandler<StoryEdit>) -> Element {
    let story = edit.story.clone();
    let id = story.id;
    let mut sel_photo = use_signal(|| 0usize);
    let t = use_signal(|| 0.0f64);
    let boxsel = use_signal(|| None::<(f64, f64, f64, f64)>);
    let mut label = use_signal(String::new);
    let mut spotlight = use_signal(|| true);
    let mut status = use_signal(String::new);

    let Some(audio_url) = story.audio_url.clone() else {
        return rsx! { section { h2 { "2. Photo cues" } p { "Add a recording first." } } };
    };
    if story.photos.is_empty() {
        return rsx! { section { h2 { "2. Photo cues" } p { "This story has no photos yet." } } };
    }
    let n_photos = story.photos.len();
    let sel = sel_photo().min(n_photos - 1);
    let photo = story.photos[sel].clone();
    let on_this_photo: Vec<Cue> = story.cues.iter().filter(|c| c.photo == sel).cloned().collect();
    let preview = state_at(&story.cues, t(), n_photos);
    let preview_photo = story.photos[preview.photo.min(n_photos - 1)].clone();

    let mut add = move |kind: CueKind| {
        let (x, y, w, h) = match (kind, boxsel()) {
            (CueKind::Full, _) => (0.0, 0.0, 100.0, 100.0),
            (_, Some(b)) if b.2 > 1.0 && b.3 > 1.0 => b,
            _ => {
                status.set("Drag a box on the photo first.".into());
                return;
            }
        };
        let cue = CueInput { at: t(), kind, photo: sel, x, y, w, h, label: label(), spotlight: spotlight() };
        spawn(async move {
            match add_story_cue(token(), id, cue).await {
                Ok(e) => {
                    status.set(String::new());
                    label.set(String::new());
                    on_saved.call(e);
                }
                Err(e) => status.set(format!("Couldn't add the cue: {e}")),
            }
        });
    };

    rsx! {
        section {
            h2 { "2. Photo cues" }
            p { class: "muted",
                "Play the finished audio. When you reach a moment where the photo should change, pause, pick the photo, "
                "drag a box around what matters, and add a cue. Circles stay until the photo changes or you add “Whole photo”."
            }
            audio {
                id: "ed-out",
                controls: true,
                preload: "metadata",
                src: "{audio_url}",
                onmounted: move |_| follow_audio_time("ed-out", t),
            }
            div { class: "thumbs editor-thumbs",
                for (j, p) in story.photos.iter().enumerate() {
                    img {
                        key: "{j}",
                        class: if j == sel { "active" },
                        src: "{p.url}",
                        title: "Photo {j + 1}",
                        onclick: move |_| sel_photo.set(j),
                    }
                }
            }
            div { class: "workbench",
                div {
                    h3 { "Photo {sel + 1}: drag a box" }
                    BoxDrawer { photo: photo.clone(), boxsel, existing: on_this_photo }
                    div { class: "cue-form",
                        span { class: "clock", "at {fmt_time(t())}" }
                        input { placeholder: "Name, for circles (optional)", value: "{label}", oninput: move |e| label.set(e.value()) }
                        label { class: "check",
                            input { r#type: "checkbox", checked: spotlight(), onchange: move |e| spotlight.set(e.checked()) }
                            " Spotlight"
                        }
                    }
                    div { class: "row",
                        button { onclick: move |_| add(CueKind::Zoom), "Zoom to box" }
                        button { onclick: move |_| add(CueKind::Circle), "Circle in box" }
                        button { onclick: move |_| add(CueKind::Full), "Whole photo" }
                        span { class: "status", "{status}" }
                    }
                }
                div {
                    h3 { "What the family sees at {fmt_time(t())}" }
                    div { class: "photo-frame preview",
                        PhotoStage { photo: preview_photo, state: preview.clone(), uid: "preview" }
                    }
                }
            }

            if !story.cues.is_empty() {
                table { class: "cue-list",
                    thead { tr { th { "Time" } th { "What" } th { "Photo" } th { "Name" } th {} } }
                    tbody {
                        for c in story.cues.iter() {
                            {
                                let at = c.at;
                                let cue_id = c.id;
                                let what = match c.kind {
                                    CueKind::Zoom => "Zoom",
                                    CueKind::Circle if c.spotlight => "Circle + spotlight",
                                    CueKind::Circle => "Circle",
                                    CueKind::Full => "Whole photo",
                                };
                                rsx! {
                                    tr { key: "{c.id}",
                                        td { button { class: "small link", onclick: move |_| seek("ed-out", at, false), "{fmt_time(at)}" } }
                                        td { "{what}" }
                                        td { "{c.photo + 1}" }
                                        td { "{c.label}" }
                                        td {
                                            button {
                                                class: "small danger",
                                                onclick: move |_| {
                                                    spawn(async move {
                                                        match delete_story_cue(token(), id, cue_id).await {
                                                            Ok(e) => on_saved.call(e),
                                                            Err(e) => status.set(format!("Couldn't delete: {e}")),
                                                        }
                                                    });
                                                },
                                                "Delete"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A photo you can drag a box on. Shows existing cues on it as faint outlines.
#[component]
fn BoxDrawer(photo: Photo, boxsel: Signal<Option<(f64, f64, f64, f64)>>, existing: Vec<Cue>) -> Element {
    let mut mounted = use_signal(|| None::<Rc<MountedData>>);
    // Size of the photo on screen, measured when it appears and again on each drag.
    let mut size = use_signal(|| None::<(f64, f64)>);
    // Drag start, in pixels from the photo's top-left corner.
    let mut start = use_signal(|| None::<(f64, f64)>);
    let measure = move || {
        spawn(async move {
            if let Some(m) = mounted() {
                if let Ok(r) = m.get_client_rect().await {
                    size.set(Some((r.size.width, r.size.height)));
                }
            }
        });
    };
    let mut update = move |x: f64, y: f64| {
        if let (Some((sx, sy)), Some((w, h))) = (start(), size()) {
            let p = |v: f64, max: f64| (v / max * 100.0).clamp(0.0, 100.0);
            let (x0, y0, x1, y1) = (p(sx, w), p(sy, h), p(x, w), p(y, h));
            boxsel.set(Some((x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs())));
        }
    };
    let aspect = if photo.aspect > 0.0 { photo.aspect } else { 4.0 / 3.0 };

    rsx! {
        div {
            class: "drawer",
            style: "--ar: {aspect};",
            onmounted: move |e| {
                mounted.set(Some(e.data()));
                measure();
            },
            onmousedown: move |e| {
                e.prevent_default();
                measure();
                let p = e.element_coordinates();
                start.set(Some((p.x, p.y)));
                boxsel.set(None);
            },
            onmousemove: move |e| {
                let p = e.element_coordinates();
                update(p.x, p.y);
            },
            onmouseup: move |e| {
                let p = e.element_coordinates();
                update(p.x, p.y);
                start.set(None);
            },
            onmouseleave: move |_| start.set(None),
            img { src: "{photo.url}", draggable: "false" }
            svg { class: "marks", view_box: "0 0 100 100", preserve_aspect_ratio: "none",
                for c in existing.iter() {
                    if c.kind == CueKind::Circle {
                        ellipse {
                            key: "{c.id}", class: "old-circle",
                            cx: "{c.x + c.w / 2.0}", cy: "{c.y + c.h / 2.0}", rx: "{c.w / 2.0}", ry: "{c.h / 2.0}",
                        }
                    } else if c.kind == CueKind::Zoom {
                        rect { key: "{c.id}", class: "old-zoom", x: "{c.x}", y: "{c.y}", width: "{c.w}", height: "{c.h}" }
                    }
                }
                if let Some((x, y, w, h)) = boxsel() {
                    rect { class: "new-box", x: "{x}", y: "{y}", width: "{w}", height: "{h}" }
                }
            }
        }
    }
}
