use dioxus::prelude::*;
use serde::{Deserialize, Serialize};

#[cfg(feature = "server")]
mod audio;
mod editor;
#[cfg(feature = "server")]
mod server;
mod stage;

use editor::StoryEditor;
use stage::{state_at, PhotoStage, StageState};

const MAIN_CSS: Asset = asset!("/assets/main.css");

// ---------- Shared data (sent from server to browser) ----------

#[derive(Clone, PartialEq, Serialize, Deserialize, Default, Debug)]
pub struct Photo {
    pub url: String,
    pub caption: String,
    /// width / height, so zoom boxes line up with the real picture.
    pub aspect: f64,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize, Debug, Default)]
pub enum CueKind {
    /// Pan and zoom to a box on a photo.
    #[default]
    Zoom,
    /// Draw a circle (with optional name and spotlight) on a photo.
    Circle,
    /// Show a whole photo, clearing zoom and circles.
    Full,
}

/// Something that happens to the photo at a moment in the recording.
/// Box values are percentages of the photo (0-100).
#[derive(Clone, PartialEq, Serialize, Deserialize, Default, Debug)]
pub struct Cue {
    pub id: i64,
    /// Seconds into the audio the family hears.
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

#[derive(Clone, PartialEq, Serialize, Deserialize, Default, Debug)]
pub struct Story {
    pub id: i64,
    pub slug: String,
    pub title: String,
    pub chapter: String,
    pub era: String,
    pub audio_url: Option<String>,
    pub transcript: String,
    pub photos: Vec<Photo>,
    pub cues: Vec<Cue>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Default, Debug)]
pub struct BookInfo {
    pub title: String,
    pub subtitle: String,
    pub dedication: String,
    pub cover_url: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize, Default, Debug)]
pub struct Book {
    pub info: BookInfo,
    pub stories: Vec<Story>,
}

#[server]
async fn get_book() -> Result<Book> {
    Ok(server::load_book()?)
}

// ---------- Viewer preferences (saved in the browser) ----------

static THEME: GlobalSignal<String> = Signal::global(|| "classic".to_string());
static TEXT_SCALE: GlobalSignal<f64> = Signal::global(|| 1.0);
static SPEED: GlobalSignal<f64> = Signal::global(|| 1.0);

const THEMES: [(&str, &str); 5] = [
    ("classic", "Classic"),
    ("heirloom", "Heirloom"),
    ("modern", "Modern"),
    ("night", "Night"),
    ("large", "Large Print"),
];

fn save_prefs() {
    let js = format!(
        "localStorage.setItem('gs-theme','{}');localStorage.setItem('gs-scale','{}');localStorage.setItem('gs-speed','{}');\
         document.querySelectorAll('audio').forEach(a=>a.playbackRate={});",
        THEME(),
        TEXT_SCALE(),
        SPEED(),
        SPEED()
    );
    document::eval(&js);
}

// ---------- Routes ----------

#[derive(Routable, Clone, PartialEq)]
enum Route {
    #[route("/")]
    Home {},
    #[route("/s/:slug")]
    StoryPage { slug: String },
    #[route("/admin")]
    Admin {},
    #[route("/admin/story/:id")]
    StoryEditor { id: i64 },
}

fn main() {
    #[cfg(feature = "server")]
    dioxus::serve(|| async move { server::router(App) });

    #[cfg(not(feature = "server"))]
    dioxus::launch(App);
}

#[component]
fn App() -> Element {
    // Load saved preferences once the page is running in the browser.
    use_effect(|| {
        spawn(async move {
            let js = "return [localStorage.getItem('gs-theme')||'',localStorage.getItem('gs-scale')||'',localStorage.getItem('gs-speed')||''];";
            if let Ok(v) = document::eval(js).join::<Vec<String>>().await {
                if THEMES.iter().any(|(k, _)| *k == v[0]) {
                    *THEME.write() = v[0].clone();
                }
                if let Ok(s) = v[1].parse::<f64>() {
                    *TEXT_SCALE.write() = s.clamp(0.8, 1.6);
                }
                if let Ok(s) = v[2].parse::<f64>() {
                    *SPEED.write() = s.clamp(0.5, 2.0);
                }
            }
        });
    });

    rsx! {
        document::Title { "Grammy's Stories" }
        document::Meta { name: "viewport", content: "width=device-width, initial-scale=1" }
        document::Stylesheet { href: MAIN_CSS }
        div {
            class: "app",
            "data-theme": "{THEME}",
            style: "--text-scale: {TEXT_SCALE};",
            Router::<Route> {}
        }
    }
}

// ---------- Toolbar ----------

#[component]
fn Toolbar() -> Element {
    rsx! {
        div { class: "toolbar",
            label {
                "Theme "
                select {
                    value: "{THEME}",
                    onchange: move |e| {
                        *THEME.write() = e.value();
                        save_prefs();
                    },
                    for (key, name) in THEMES {
                        option { value: key, selected: THEME() == key, "{name}" }
                    }
                }
            }
            div { class: "text-size",
                button {
                    title: "Smaller text",
                    onclick: move |_| {
                        let s = (TEXT_SCALE() - 0.1).max(0.8);
                        *TEXT_SCALE.write() = (s * 10.0).round() / 10.0;
                        save_prefs();
                    },
                    "A−"
                }
                button {
                    title: "Bigger text",
                    onclick: move |_| {
                        let s = (TEXT_SCALE() + 0.1).min(1.6);
                        *TEXT_SCALE.write() = (s * 10.0).round() / 10.0;
                        save_prefs();
                    },
                    "A+"
                }
            }
            label {
                "Speed "
                select {
                    onchange: move |e| {
                        if let Ok(s) = e.value().parse::<f64>() {
                            *SPEED.write() = s;
                            save_prefs();
                        }
                    },
                    for s in [0.75, 1.0, 1.25, 1.5] {
                        option { value: "{s}", selected: SPEED() == s, "{s}×" }
                    }
                }
            }
        }
    }
}

// ---------- Book pages ----------

#[derive(Clone, PartialEq)]
enum PageKind {
    Cover,
    Dedication,
    Contents,
    StoryPhoto(usize),
    StoryText(usize),
    /// Phone view: photo and text together.
    StoryFull(usize),
    BackCover,
}

/// Page order: cover, dedication, contents, then a photo page + text page per story, back cover.
/// Leaf k shows page 2k on its front (right side) and page 2k+1 on its back (left side once turned).
fn build_pages(book: &Book) -> Vec<PageKind> {
    let mut pages = vec![PageKind::Cover, PageKind::Dedication, PageKind::Contents];
    for i in 0..book.stories.len() {
        pages.push(PageKind::StoryPhoto(i));
        pages.push(PageKind::StoryText(i));
    }
    pages.push(PageKind::BackCover);
    pages
}

/// Phone view: one page per story.
fn build_single_pages(book: &Book) -> Vec<PageKind> {
    let mut pages = vec![PageKind::Cover, PageKind::Dedication, PageKind::Contents];
    pages.extend((0..book.stories.len()).map(PageKind::StoryFull));
    pages.push(PageKind::BackCover);
    pages
}

/// Number of leaves to turn so a story's photo page sits on the left of the spread.
fn leaves_to_story(i: usize) -> usize {
    i + 2
}

#[component]
fn Home() -> Element {
    let book = use_server_future(get_book)?;
    let book = book.read();
    match &*book {
        Some(Ok(book)) => rsx! {
            Toolbar {}
            BookView { book: book.clone() }
        },
        Some(Err(e)) => rsx! { p { class: "error", "Couldn't load the book: {e}" } },
        None => rsx! { p { class: "loading", "Opening the book…" } },
    }
}

#[component]
fn BookView(book: Book) -> Element {
    let pages = build_pages(&book);
    let leaves = pages.len() / 2;
    let mut turned = use_signal(|| 0usize);
    let mut last_flipped = use_signal(|| None::<usize>);
    // Single-page view for phones.
    let single = build_single_pages(&book);
    let mut page_idx = use_signal(|| 0usize);
    let npages = single.len();

    let mut go_to = move |n: usize| {
        let cur = turned();
        if n == cur {
            return;
        }
        last_flipped.set(Some(if n > cur { n - 1 } else { n }));
        turned.set(n.min(leaves));
    };

    let state = if turned() == 0 {
        "book closed-front"
    } else if turned() == leaves {
        "book closed-back"
    } else {
        "book open"
    };

    rsx! {
        // ----- Desktop / tablet: two-page spread with turning leaves -----
        div {
            class: "spread-view",
            tabindex: "0",
            onkeydown: move |e| match e.key() {
                Key::ArrowRight => go_to((turned() + 1).min(leaves)),
                Key::ArrowLeft => go_to(turned().saturating_sub(1)),
                _ => {}
            },
            div { class: "{state}",
                for k in 0..leaves {
                    {
                        let is_turned = k < turned();
                        let hard = k == 0 || k == leaves - 1;
                        let z = if last_flipped() == Some(k) { 999 } else if is_turned { k + 1 } else { leaves - k };
                        let front = pages[2 * k].clone();
                        let back = pages[2 * k + 1].clone();
                        rsx! {
                            div {
                                key: "{k}",
                                class: if is_turned { "leaf turned" } else { "leaf" },
                                class: if hard { "hard" },
                                style: "z-index: {z};",
                                onclick: move |_| if k < turned() { go_to(k) } else { go_to(k + 1) },
                                div { class: "face front",
                                    PageContent { book: book.clone(), page: front, view: "spread", on_jump: move |n| go_to(n) }
                                }
                                div { class: "face back",
                                    PageContent { book: book.clone(), page: back, view: "spread", on_jump: move |n| go_to(n) }
                                }
                            }
                        }
                    }
                }
            }
            div { class: "nav",
                button { disabled: turned() == 0, onclick: move |_| go_to(turned().saturating_sub(1)), "‹ Back" }
                button { onclick: move |_| go_to(1), "Contents" }
                button { disabled: turned() == leaves, onclick: move |_| go_to((turned() + 1).min(leaves)), "Next ›" }
            }
        }

        // ----- Phone: one page at a time -----
        div { class: "single-view",
            div {
                key: "{page_idx}",
                class: "single-page",
                class: if matches!(single[page_idx()], PageKind::Cover | PageKind::BackCover) { "hard" },
                PageContent {
                    book: book.clone(),
                    page: single[page_idx()].clone(),
                    view: "single",
                    on_jump: move |n: usize| {
                        // n = story index + 2; that story's page is at index story + 3.
                        page_idx.set((n + 1).min(npages - 1));
                    },
                }
            }
            div { class: "nav",
                button { disabled: page_idx() == 0, onclick: move |_| page_idx.set(page_idx().saturating_sub(1)), "‹ Back" }
                button { onclick: move |_| page_idx.set(2), "Contents" }
                button { disabled: page_idx() + 1 >= npages, onclick: move |_| page_idx.set((page_idx() + 1).min(npages - 1)), "Next ›" }
            }
        }
    }
}

#[component]
fn PageContent(book: Book, page: PageKind, view: String, on_jump: EventHandler<usize>) -> Element {
    match page {
        PageKind::Cover => rsx! {
            div { class: "page cover",
                div { class: "cover-inner",
                    if let Some(url) = &book.info.cover_url {
                        div { class: "cover-photo", img { src: "{url}", alt: "" } }
                    }
                    h1 { class: "stamped", "{book.info.title}" }
                    if !book.info.subtitle.is_empty() {
                        p { class: "stamped small", "{book.info.subtitle}" }
                    }
                    p { class: "hint", "Tap to open" }
                }
            }
        },
        PageKind::BackCover => rsx! {
            div { class: "page cover back-cover",
                div { class: "cover-inner",
                    p { class: "stamped small", "{book.stories.len()} stories" }
                }
            }
        },
        PageKind::Dedication => rsx! {
            div { class: "page paper dedication",
                if book.info.dedication.is_empty() {
                    p { em { "For the whole family." } }
                } else {
                    for line in book.info.dedication.lines() {
                        p { em { "{line}" } }
                    }
                }
            }
        },
        PageKind::Contents => {
            let mut last_chapter = String::new();
            rsx! {
                div { class: "page paper contents",
                    h2 { "Contents" }
                    if book.stories.is_empty() {
                        p { class: "muted", "No stories yet. Add the first one at /admin." }
                    }
                    ol {
                        for (i, s) in book.stories.iter().enumerate() {
                            {
                                let show_chapter = !s.chapter.is_empty() && s.chapter != last_chapter;
                                last_chapter = s.chapter.clone();
                                rsx! {
                                    if show_chapter {
                                        li { class: "chapter-head", "{s.chapter}" }
                                    }
                                    li {
                                        class: "toc-entry",
                                        onclick: move |e| {
                                            e.stop_propagation();
                                            on_jump.call(leaves_to_story(i));
                                        },
                                        span { class: "toc-title", "{s.title}" }
                                        span { class: "toc-dots" }
                                        span { class: "toc-era", "{s.era}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        PageKind::StoryPhoto(i) => {
            let s = book.stories[i].clone();
            rsx! { PhotoPage { story: s, view } }
        }
        PageKind::StoryText(i) => rsx! { TextPage { story: book.stories[i].clone() } },
        PageKind::StoryFull(i) => {
            let s = book.stories[i].clone();
            rsx! {
                PhotoPage { story: s.clone(), view }
                TextPage { story: s }
            }
        }
    }
}

#[component]
fn PhotoPage(story: Story, view: String) -> Element {
    let mut shown = use_signal(|| 0usize);
    let time = use_signal(|| 0.0f64);
    let started = use_signal(|| false);

    // Once the recording has started, the cues decide what's on screen.
    let state = if started() && !story.cues.is_empty() {
        state_at(&story.cues, time(), story.photos.len())
    } else {
        StageState { photo: shown(), ..StageState::default() }
    };
    let photo = story.photos.get(state.photo).cloned();

    rsx! {
        div { class: "page paper story-photo",
            div { class: "photo-frame",
                if let Some(p) = &photo {
                    PhotoStage { photo: p.clone(), state: state.clone(), uid: format!("{}-{}", view, story.id) }
                } else {
                    div { class: "no-photo", "{story.title}" }
                }
                if let Some(url) = &story.audio_url {
                    PlayButton { audio_url: url.clone(), dom_id: format!("a-{}-{}", view, story.id), time, started }
                }
            }
            if let Some(p) = &photo {
                if !p.caption.is_empty() { p { class: "caption", "{p.caption}" } }
            }
            if story.photos.len() > 1 {
                div { class: "thumbs",
                    for (j, p) in story.photos.iter().enumerate() {
                        img {
                            key: "{j}",
                            class: if j == state.photo { "active" },
                            src: "{p.url}",
                            alt: "",
                            onclick: move |e| {
                                e.stop_propagation();
                                shown.set(j);
                            },
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn TextPage(story: Story) -> Element {
    rsx! {
        div { class: "page paper story-text",
            if !story.chapter.is_empty() { p { class: "chapter-label", "{story.chapter}" } }
            h2 { "{story.title}" }
            if !story.era.is_empty() { p { class: "era", "{story.era}" } }
            div {
                class: "transcript",
                // Let the text be selected and scrolled without turning the page.
                onclick: move |e| e.stop_propagation(),
                for para in story.transcript.split("\n\n").filter(|p| !p.trim().is_empty()) {
                    p { "{para.trim()}" }
                }
            }
        }
    }
}

/// Start sending an audio element's current time to `time` (about 4 times a second).
pub fn follow_audio_time(dom_id: &str, mut time: Signal<f64>) {
    let js = format!(
        "const a=document.getElementById('{dom_id}');\
         if(a){{const s=()=>dioxus.send(a.currentTime);\
         a.addEventListener('timeupdate',s);a.addEventListener('seeked',s);s();}}\
         await new Promise(()=>{{}});"
    );
    let mut e = document::eval(&js);
    spawn(async move {
        while let Ok(t) = e.recv::<f64>().await {
            time.set(t);
        }
    });
}

#[component]
fn PlayButton(audio_url: String, dom_id: String, time: Signal<f64>, started: Signal<bool>) -> Element {
    let mut playing = use_signal(|| false);
    let mut listening = use_signal(|| false);
    let id = dom_id.clone();
    rsx! {
        audio {
            id: "{dom_id}",
            src: "{audio_url}",
            preload: "none",
            onplay: move |_| playing.set(true),
            onpause: move |_| playing.set(false),
            onended: move |_| playing.set(false),
        }
        button {
            class: if playing() { "play-btn playing" } else { "play-btn" },
            "aria-label": if playing() { "Pause" } else { "Play story" },
            onclick: move |e| {
                e.stop_propagation();
                if !listening() {
                    listening.set(true);
                    follow_audio_time(&id, time);
                }
                started.set(true);
                // Pause any other story that's playing, then toggle this one.
                let js = format!(
                    "const a=document.getElementById('{id}');\
                     document.querySelectorAll('audio').forEach(x=>{{if(x!==a)x.pause()}});\
                     a.playbackRate={};\
                     if(a.paused){{a.play()}}else{{a.pause()}}",
                    SPEED()
                );
                document::eval(&js);
            },
            if playing() { "❚❚" } else { "▶" }
        }
    }
}

// ---------- Single story page (stable link for future QR codes) ----------

#[component]
fn StoryPage(slug: String) -> Element {
    let book = use_server_future(get_book)?;
    let book = book.read();
    let Some(Ok(book)) = &*book else {
        return rsx! { p { class: "loading", "Loading…" } };
    };
    let Some(story) = book.stories.iter().find(|s| s.slug == slug).cloned() else {
        return rsx! {
            div { class: "standalone",
                p { "That story isn't here." }
                Link { to: Route::Home {}, "Open the book" }
            }
        };
    };
    rsx! {
        Toolbar {}
        div { class: "standalone",
            PhotoPage { story: story.clone(), view: "standalone" }
            TextPage { story: story.clone() }
            p { Link { to: Route::Home {}, "← Open the whole book" } }
        }
    }
}

// ---------- Admin (only you add stories) ----------

#[component]
fn Admin() -> Element {
    let book = use_server_future(get_book)?;
    let book = book.read();
    let (info, stories) = match &*book {
        Some(Ok(b)) => (b.info.clone(), b.stories.clone()),
        _ => (BookInfo::default(), vec![]),
    };
    rsx! {
        div { class: "admin",
            h1 { "Book admin" }
            p { class: "muted",
                "Every form needs the admin token (the ADMIN_TOKEN you started the server with). "
                Link { to: Route::Home {}, "View the book" }
            }

            section {
                h2 { "Add a story" }
                form { action: "/upload/story", method: "post", enctype: "multipart/form-data",
                    label { "Title" input { name: "title", required: true, placeholder: "The farmhouse on Route 40" } }
                    label { "Life chapter" input { name: "chapter", placeholder: "Childhood" } }
                    label { "Era / year" input { name: "era", placeholder: "1952" } }
                    label { "Order in book" input { name: "sort_order", r#type: "number", value: "{stories.len() + 1}" } }
                    label { "Recording (mp3, m4a, wav, ogg, webm)" input { name: "audio", r#type: "file", accept: "audio/*" } }
                    label { "Transcript file from Otter (.txt or .srt)" input { name: "transcript_file", r#type: "file", accept: ".txt,.srt,.vtt" } }
                    label { "…or paste the cleaned transcript (blank line between paragraphs)"
                        textarea { name: "transcript", rows: "8" }
                    }
                    label { "Photos (jpg, png, webp) — first one is the main photo" input { name: "photos", r#type: "file", accept: "image/jpeg,image/png,image/webp", multiple: true } }
                    label { "Photo captions, one per line, same order" textarea { name: "captions", rows: "3" } }
                    label { "Admin token" input { name: "token", r#type: "password", required: true } }
                    button { r#type: "submit", "Add story" }
                }
            }

            section {
                h2 { "Stories ({stories.len()})" }
                if stories.is_empty() { p { class: "muted", "None yet." } }
                ul { class: "admin-list",
                    for s in stories.iter() {
                        li { key: "{s.id}",
                            span { "{s.title} " small { class: "muted", "/s/{s.slug}" } }
                            Link { class: "edit-link", to: Route::StoryEditor { id: s.id }, "Edit audio & cues" }
                            form { action: "/upload/delete/{s.id}", method: "post", class: "inline",
                                input { name: "token", r#type: "password", placeholder: "token", required: true }
                                button { r#type: "submit", class: "danger", "Delete" }
                            }
                        }
                    }
                }
            }

            section {
                h2 { "Book cover and dedication" }
                form { action: "/upload/book", method: "post", enctype: "multipart/form-data",
                    label { "Book title" input { name: "title", value: "{info.title}" } }
                    label { "Subtitle" input { name: "subtitle", value: "{info.subtitle}" } }
                    label { "Dedication" textarea {
                            name: "dedication",
                            rows: "3",
                            // Fill after hydration; SSR'd textarea text picks up hydration markers.
                            onmounted: {
                                let text = info.dedication.clone();
                                move |_| {
                                    let e = document::eval(
                                        "const v = await dioxus.recv(); document.querySelector('textarea[name=dedication]').value = v;",
                                    );
                                    let _ = e.send(text.clone());
                                }
                            },
                        } }
                    label { "Cover photo (leave empty to keep the current one)" input { name: "cover", r#type: "file", accept: "image/jpeg,image/png,image/webp" } }
                    label { "Admin token" input { name: "token", r#type: "password", required: true } }
                    button { r#type: "submit", "Save book settings" }
                }
            }
        }
    }
}
