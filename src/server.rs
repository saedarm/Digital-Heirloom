//! Server side: SQLite storage, file uploads, and media serving.

use crate::audio;
use crate::editor::{CueInput, StoryEdit};
use crate::{Book, BookInfo, Cue, CueKind, Photo, Story};
use axum::{
    extract::{DefaultBodyLimit, Form as UrlForm, Multipart, Path, Request},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{Html, IntoResponse, Redirect, Response},
    routing::{get, post},
    Router,
};
use dioxus::prelude::Element;
use rusqlite::{params, Connection, OptionalExtension};
use std::{
    path::PathBuf,
    sync::{Mutex, OnceLock},
    time::{SystemTime, UNIX_EPOCH},
};
use tower_http::services::ServeDir;

static DB: OnceLock<Mutex<Connection>> = OnceLock::new();

fn data_dir() -> PathBuf {
    std::env::var("DATA_DIR").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("data"))
}

fn media_dir() -> PathBuf {
    data_dir().join("media")
}

fn db() -> std::sync::MutexGuard<'static, Connection> {
    DB.get().expect("database not initialised").lock().unwrap()
}

const SCHEMA: &str = "
PRAGMA foreign_keys = ON;
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS stories (
    id          INTEGER PRIMARY KEY,
    slug        TEXT NOT NULL UNIQUE,
    title       TEXT NOT NULL,
    chapter     TEXT NOT NULL DEFAULT '',
    era         TEXT NOT NULL DEFAULT '',
    audio_path  TEXT,
    transcript  TEXT NOT NULL DEFAULT '',
    srt_path    TEXT,
    sort_order  INTEGER NOT NULL DEFAULT 0,
    created_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
CREATE TABLE IF NOT EXISTS photos (
    id              INTEGER PRIMARY KEY,
    story_id        INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    path            TEXT NOT NULL,
    caption         TEXT NOT NULL DEFAULT '',
    show_at_seconds REAL,
    sort_order      INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS cues (
    id          INTEGER PRIMARY KEY,
    story_id    INTEGER NOT NULL REFERENCES stories(id) ON DELETE CASCADE,
    at_original REAL NOT NULL,          -- seconds into the unedited recording
    kind        TEXT NOT NULL,          -- zoom | circle | full
    photo       INTEGER NOT NULL DEFAULT 0,
    x REAL NOT NULL DEFAULT 0, y REAL NOT NULL DEFAULT 0,
    w REAL NOT NULL DEFAULT 100, h REAL NOT NULL DEFAULT 100,
    label       TEXT NOT NULL DEFAULT '',
    spotlight   INTEGER NOT NULL DEFAULT 0
);
";

/// Columns added after the first version. Each is added if missing.
const STORY_COLUMNS: &[(&str, &str)] = &[
    ("sources", "TEXT NOT NULL DEFAULT '[]'"), // JSON list of uploaded recordings
    ("original_path", "TEXT"),                 // the sources joined into one file
    ("cuts", "TEXT NOT NULL DEFAULT '[]'"),    // JSON list of [start, end] in original seconds
    ("cleanup", "INTEGER NOT NULL DEFAULT 0"),
    ("duration", "REAL"),                      // length of the original, in seconds
];

fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(SCHEMA)?;
    let existing: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('stories')")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for (name, def) in STORY_COLUMNS {
        if !existing.iter().any(|c| c == name) {
            conn.execute_batch(&format!("ALTER TABLE stories ADD COLUMN {name} {def}"))?;
        }
    }
    // Stories uploaded before audio editing existed: their one file is the source.
    conn.execute_batch(
        "UPDATE stories SET sources = json_array(audio_path), original_path = audio_path
         WHERE audio_path IS NOT NULL AND original_path IS NULL",
    )
}

/// Build the axum router: Dioxus app + upload routes + /media files.
pub fn router(app: fn() -> Element) -> anyhow::Result<Router> {
    std::fs::create_dir_all(media_dir())?;
    if DB.get().is_none() {
        let conn = Connection::open(data_dir().join("stories.db"))?;
        migrate(&conn)?;
        let _ = DB.set(Mutex::new(conn));
    }
    if admin_token().is_none() {
        eprintln!("WARNING: ADMIN_TOKEN is not set, so uploads are disabled.");
    }

    let uploads = Router::new()
        .route("/upload/story", post(upload_story))
        .route("/upload/book", post(upload_book))
        .route("/upload/delete/{id}", post(delete_story))
        .route("/upload/append/{id}", post(append_recording))
        .layer(DefaultBodyLimit::max(1024 * 1024 * 1024)); // 1 GB, for long recordings

    if family_password().is_none() {
        eprintln!("NOTE: FAMILY_PASSWORD is not set, so anyone with the address can view the book.");
    }

    Ok(dioxus::server::router(app)
        .merge(uploads)
        .nest_service("/media", ServeDir::new(media_dir()))
        .route("/login", get(login_page).post(login_submit))
        .layer(middleware::from_fn(family_gate)))
}

// ---------- Family password ----------
//
// One shared password for the whole family. Once entered, a cookie keeps the
// device signed in for a year. Set FAMILY_PASSWORD to turn it on.

const COOKIE: &str = "heirloom";

fn family_password() -> Option<String> {
    std::env::var("FAMILY_PASSWORD").ok().filter(|p| !p.is_empty())
}

/// What the cookie holds: a hash of the password, so the password itself
/// never sits in the browser. Changing FAMILY_PASSWORD signs everyone out.
fn session_value(password: &str) -> String {
    // FNV-1a: fixed algorithm, so cookies survive server updates.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in "digital-heirloom-session:".bytes().chain(password.bytes()) {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

fn has_session(headers: &HeaderMap, password: &str) -> bool {
    let want = format!("{COOKIE}={}", session_value(password));
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .any(|c| c.trim() == want)
}

async fn family_gate(req: Request, next: Next) -> Response {
    let Some(pw) = family_password() else {
        return next.run(req).await;
    };
    if req.uri().path() == "/login" || has_session(req.headers(), &pw) {
        return next.run(req).await;
    }
    // Pages go to the login screen; anything else (audio, photos, data) is refused.
    let wants_page = req
        .headers()
        .get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("text/html"));
    if wants_page {
        Redirect::to("/login").into_response()
    } else {
        StatusCode::UNAUTHORIZED.into_response()
    }
}

fn login_html(error: bool) -> Html<String> {
    let msg = if error { "<p class='err'>That's not the family password. Try again.</p>" } else { "" };
    Html(format!(
        "<!doctype html><html><head><meta charset='utf-8'>\
         <meta name='viewport' content='width=device-width, initial-scale=1'>\
         <title>Family stories</title><style>\
         body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;\
         background:#e7e1d6;font-family:'Iowan Old Style',Palatino,Georgia,serif;color:#2a2622}}\
         form{{background:#fbf7ee;padding:36px 32px;border-radius:10px;box-shadow:0 6px 24px rgba(0,0,0,.15);\
         width:min(88vw,340px);text-align:center}}\
         h1{{font-size:26px;margin:0 0 6px}}p{{margin:0 0 18px;color:#7a6f63}}\
         input{{width:100%;box-sizing:border-box;font-size:20px;padding:12px;border:1px solid #ccc;border-radius:8px}}\
         button{{margin-top:14px;width:100%;font-size:20px;padding:12px;border:0;border-radius:8px;\
         background:#1f2e4a;color:#fff;cursor:pointer}}.err{{color:#b3261e}}</style></head><body>\
         <form method='post' action='/login'><h1>Family stories</h1><p>Enter the family password</p>{msg}\
         <input type='password' name='password' autofocus autocomplete='current-password'>\
         <button type='submit'>Open the book</button></form></body></html>"
    ))
}

async fn login_page() -> Html<String> {
    login_html(false)
}

#[derive(serde::Deserialize)]
struct LoginForm {
    password: String,
}

async fn login_submit(headers: HeaderMap, UrlForm(form): UrlForm<LoginForm>) -> Response {
    let Some(pw) = family_password() else {
        return Redirect::to("/").into_response();
    };
    if form.password != pw {
        // Slow down guessing.
        std::thread::sleep(std::time::Duration::from_millis(800));
        return (StatusCode::UNAUTHORIZED, login_html(true)).into_response();
    }
    let https = headers
        .get("x-forwarded-proto")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|p| p == "https");
    let cookie = format!(
        "{COOKIE}={}; Path=/; Max-Age=31536000; HttpOnly; SameSite=Lax{}",
        session_value(&pw),
        if https { "; Secure" } else { "" }
    );
    ([(header::SET_COOKIE, cookie)], Redirect::to("/")).into_response()
}

// ---------- Reading ----------

fn setting(conn: &Connection, key: &str) -> rusqlite::Result<Option<String>> {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0))
        .optional()
}

fn media_url(path: &str) -> String {
    format!("/media/{path}")
}

pub fn load_book() -> rusqlite::Result<Book> {
    let conn = db();
    let info = BookInfo {
        title: setting(&conn, "title")?.unwrap_or_else(|| "Grammy's Stories".into()),
        subtitle: setting(&conn, "subtitle")?.unwrap_or_default(),
        dedication: setting(&conn, "dedication")?.unwrap_or_default(),
        cover_url: setting(&conn, "cover_path")?.map(|p| media_url(&p)),
    };

    let mut stmt = conn.prepare(
        "SELECT id, slug, title, chapter, era, audio_path, transcript
         FROM stories ORDER BY sort_order, id",
    )?;
    let mut stories: Vec<Story> = stmt
        .query_map([], |r| {
            Ok(Story {
                id: r.get(0)?,
                slug: r.get(1)?,
                title: r.get(2)?,
                chapter: r.get(3)?,
                era: r.get(4)?,
                audio_url: r.get::<_, Option<String>>(5)?.map(|p| media_url(&p)),
                transcript: r.get(6)?,
                photos: vec![],
                cues: vec![],
            })
        })?
        .collect::<Result<_, _>>()?;

    for s in stories.iter_mut() {
        s.photos = load_photos(&conn, s.id)?;
        s.cues = load_cues(&conn, s.id)?;
    }
    Ok(Book { info, stories })
}

fn load_photos(conn: &Connection, story_id: i64) -> rusqlite::Result<Vec<Photo>> {
    conn.prepare("SELECT path, caption FROM photos WHERE story_id = ?1 ORDER BY sort_order, id")?
        .query_map([story_id], |r| {
            let path: String = r.get(0)?;
            let aspect = imagesize::size(media_dir().join(&path))
                .map(|d| d.width as f64 / d.height.max(1) as f64)
                .unwrap_or(4.0 / 3.0);
            Ok(Photo { url: media_url(&path), caption: r.get(1)?, aspect })
        })?
        .collect()
}

/// Audio editing state for one story.
struct AudioState {
    sources: Vec<String>,
    original: Option<String>,
    audio: Option<String>,
    cuts: Vec<(f64, f64)>,
    cleanup: bool,
    duration: Option<f64>,
}

impl AudioState {
    fn keeps(&self) -> Vec<(f64, f64)> {
        match self.duration {
            Some(d) => audio::keep_segments(d, &self.cuts),
            None => vec![],
        }
    }
}

fn audio_state(conn: &Connection, story_id: i64) -> rusqlite::Result<AudioState> {
    conn.query_row(
        "SELECT sources, original_path, audio_path, cuts, cleanup, duration FROM stories WHERE id = ?1",
        [story_id],
        |r| {
            Ok(AudioState {
                sources: serde_json::from_str(&r.get::<_, String>(0)?).unwrap_or_default(),
                original: r.get(1)?,
                audio: r.get(2)?,
                cuts: serde_json::from_str(&r.get::<_, String>(3)?).unwrap_or_default(),
                cleanup: r.get::<_, i64>(4)? != 0,
                duration: r.get(5)?,
            })
        },
    )
}

/// Cues with times converted to the audio the family hears.
fn load_cues(conn: &Connection, story_id: i64) -> rusqlite::Result<Vec<Cue>> {
    let keeps = audio_state(conn, story_id)?.keeps();
    let mut cues: Vec<Cue> = conn
        .prepare(
            "SELECT id, at_original, kind, photo, x, y, w, h, label, spotlight
             FROM cues WHERE story_id = ?1",
        )?
        .query_map([story_id], |r| {
            let at: f64 = r.get(1)?;
            Ok(Cue {
                id: r.get(0)?,
                at: if keeps.is_empty() { at } else { audio::to_edited(at, &keeps) },
                kind: match r.get::<_, String>(2)?.as_str() {
                    "circle" => CueKind::Circle,
                    "full" => CueKind::Full,
                    _ => CueKind::Zoom,
                },
                photo: r.get::<_, i64>(3)?.max(0) as usize,
                x: r.get(4)?,
                y: r.get(5)?,
                w: r.get(6)?,
                h: r.get(7)?,
                label: r.get(8)?,
                spotlight: r.get::<_, i64>(9)? != 0,
            })
        })?
        .collect::<Result<_, _>>()?;
    cues.sort_by(|a, b| a.at.total_cmp(&b.at).then(a.id.cmp(&b.id)));
    Ok(cues)
}

// ---------- Story editor (called from server functions in editor.rs) ----------

pub fn check_admin(token: &str) -> anyhow::Result<()> {
    match admin_token() {
        Some(t) if t == token => Ok(()),
        Some(_) => anyhow::bail!("Wrong admin token."),
        None => anyhow::bail!("ADMIN_TOKEN isn't set on the server."),
    }
}

pub fn story_edit(id: i64) -> anyhow::Result<StoryEdit> {
    // Fill in the length of older uploads the first time they're edited.
    let missing = {
        let conn = db();
        let st = audio_state(&conn, id)?;
        match (&st.original, st.duration) {
            (Some(o), None) => Some(o.clone()),
            _ => None,
        }
    };
    if let Some(o) = missing {
        let d = audio::probe_duration(&media_dir().join(&o))?;
        db().execute("UPDATE stories SET duration = ?1 WHERE id = ?2", params![d, id])?;
    }

    let book = load_book()?;
    let story = book
        .stories
        .into_iter()
        .find(|s| s.id == id)
        .ok_or_else(|| anyhow::anyhow!("No story with id {id}."))?;
    let conn = db();
    let st = audio_state(&conn, id)?;
    Ok(StoryEdit {
        story,
        original_url: st.original.as_deref().map(media_url),
        duration: st.duration.unwrap_or(0.0),
        cuts: st.cuts,
        cleanup: st.cleanup,
        recordings: st.sources.len(),
    })
}

/// Re-make the file the family hears from the original + cuts + cleanup.
fn rerender(id: i64) -> anyhow::Result<()> {
    let (st, keeps) = {
        let conn = db();
        let st = audio_state(&conn, id)?;
        let keeps = st.keeps();
        (st, keeps)
    };
    let Some(original) = st.original.clone() else {
        anyhow::bail!("This story has no recording yet.");
    };
    let untouched = !st.cleanup && keeps.len() == 1 && keeps[0].0 <= 0.0
        && (keeps[0].1 - st.duration.unwrap_or(0.0)).abs() < 0.01;
    let new_audio = if untouched {
        original.clone()
    } else {
        let name = format!("{}.m4a", unique_stem());
        audio::render(&media_dir().join(&original), &keeps, st.cleanup, &media_dir().join(&name))?;
        name
    };
    db().execute("UPDATE stories SET audio_path = ?1 WHERE id = ?2", params![new_audio, id])?;
    // Remove the previous edited file, but never an original or a source.
    if let Some(old) = st.audio {
        if old != new_audio && Some(&old) != st.original.as_ref() && !st.sources.contains(&old) {
            let _ = std::fs::remove_file(media_dir().join(old));
        }
    }
    Ok(())
}

pub fn save_audio(id: i64, cuts: Vec<(f64, f64)>, cleanup: bool) -> anyhow::Result<()> {
    let st = audio_state(&db(), id)?;
    if let Some(d) = st.duration {
        if audio::keep_segments(d, &cuts).is_empty() {
            anyhow::bail!("Those cuts would remove the whole recording.");
        }
    }
    db().execute(
        "UPDATE stories SET cuts = ?1, cleanup = ?2 WHERE id = ?3",
        params![serde_json::to_string(&cuts)?, cleanup as i64, id],
    )?;
    rerender(id)
}

pub fn add_cue(id: i64, c: CueInput) -> anyhow::Result<()> {
    let conn = db();
    let keeps = audio_state(&conn, id)?.keeps();
    let at = if keeps.is_empty() { c.at } else { audio::to_original(c.at, &keeps) };
    let kind = match c.kind {
        CueKind::Zoom => "zoom",
        CueKind::Circle => "circle",
        CueKind::Full => "full",
    };
    let clamp = |v: f64| v.clamp(0.0, 100.0);
    conn.execute(
        "INSERT INTO cues (story_id, at_original, kind, photo, x, y, w, h, label, spotlight)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
        params![
            id, at, kind, c.photo as i64,
            clamp(c.x), clamp(c.y), clamp(c.w), clamp(c.h),
            c.label.trim(), c.spotlight as i64
        ],
    )?;
    Ok(())
}

pub fn delete_cue(cue_id: i64) -> anyhow::Result<()> {
    db().execute("DELETE FROM cues WHERE id = ?1", [cue_id])?;
    Ok(())
}

// ---------- Uploads ----------

struct Upload {
    filename: String,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Form {
    text: std::collections::HashMap<String, String>,
    files: Vec<(String, Upload)>, // (field name, file)
}

impl Form {
    fn get(&self, k: &str) -> String {
        self.text.get(k).map(|s| s.trim().to_string()).unwrap_or_default()
    }
    fn files<'a>(&'a self, k: &'a str) -> impl Iterator<Item = &'a Upload> + 'a {
        self.files.iter().filter(move |(n, _)| n == k).map(|(_, u)| u)
    }
}

async fn read_form(mut mp: Multipart) -> Result<Form, Response> {
    let mut form = Form::default();
    while let Some(field) = mp.next_field().await.map_err(bad)? {
        let name = field.name().unwrap_or_default().to_string();
        match field.file_name().map(|s| s.to_string()) {
            Some(filename) => {
                let bytes = field.bytes().await.map_err(bad)?.to_vec();
                if !filename.is_empty() && !bytes.is_empty() {
                    form.files.push((name, Upload { filename, bytes }));
                }
            }
            None => {
                form.text.insert(name, field.text().await.map_err(bad)?);
            }
        }
    }
    Ok(form)
}

fn bad(e: impl std::fmt::Display) -> Response {
    error_page(StatusCode::BAD_REQUEST, &e.to_string())
}

fn error_page(code: StatusCode, msg: &str) -> Response {
    let body = format!(
        "<p style='font-family:sans-serif'>{}</p><p><a href='/admin'>Back to admin</a></p>",
        msg.replace('<', "&lt;")
    );
    (code, axum::response::Html(body)).into_response()
}

fn admin_token() -> Option<String> {
    std::env::var("ADMIN_TOKEN").ok().filter(|t| !t.is_empty())
}

fn check_token(form: &Form) -> Result<(), Response> {
    match admin_token() {
        Some(t) if t == form.get("token") => Ok(()),
        Some(_) => Err(error_page(StatusCode::UNAUTHORIZED, "Wrong admin token.")),
        None => Err(error_page(StatusCode::FORBIDDEN, "ADMIN_TOKEN isn't set on the server.")),
    }
}

const AUDIO_EXT: &[&str] = &["mp3", "m4a", "wav", "ogg", "webm", "aac"];
const PHOTO_EXT: &[&str] = &["jpg", "jpeg", "png", "webp", "gif"];

fn extension(filename: &str) -> String {
    filename.rsplit('.').next().unwrap_or("").to_ascii_lowercase()
}

/// Save a file under data/media with a unique name; returns the name relative to media/.
fn save_file(u: &Upload, allowed: &[&str]) -> Result<String, Response> {
    let ext = extension(&u.filename);
    if !allowed.contains(&ext.as_str()) {
        return Err(error_page(
            StatusCode::BAD_REQUEST,
            &format!("{} isn't an accepted file type ({}).", u.filename, allowed.join(", ")),
        ));
    }
    let name = format!("{}.{ext}", unique_stem());
    std::fs::write(media_dir().join(&name), &u.bytes).map_err(bad)?;
    Ok(name)
}

fn unique_stem() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
    format!("{nanos}-{}", N.fetch_add(1, Ordering::Relaxed))
}

fn slugify(title: &str) -> String {
    let mut out = String::new();
    for c in title.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let out = out.trim_matches('-').to_string();
    if out.is_empty() { "story".into() } else { out }
}

fn unique_slug(conn: &Connection, base: &str) -> rusqlite::Result<String> {
    let mut slug = base.to_string();
    let mut n = 2;
    while conn
        .query_row("SELECT 1 FROM stories WHERE slug = ?1", [&slug], |_| Ok(()))
        .optional()?
        .is_some()
    {
        slug = format!("{base}-{n}");
        n += 1;
    }
    Ok(slug)
}

/// Turn an Otter export (.txt with "Speaker  0:00" header lines, or .srt/.vtt) into
/// plain paragraphs separated by blank lines.
fn clean_transcript(filename: &str, raw: &str) -> String {
    let ext = extension(filename);
    if ext == "srt" || ext == "vtt" {
        // Each cue: optional number line, a "-->" timing line, then text lines.
        let mut cues: Vec<String> = vec![];
        let mut cur = String::new();
        for line in raw.lines() {
            let t = line.trim();
            if t.is_empty() {
                if !cur.is_empty() {
                    cues.push(std::mem::take(&mut cur));
                }
            } else if t.contains("-->") || t.chars().all(|c| c.is_ascii_digit()) || t == "WEBVTT" {
                continue;
            } else {
                if !cur.is_empty() {
                    cur.push(' ');
                }
                cur.push_str(t);
            }
        }
        if !cur.is_empty() {
            cues.push(cur);
        }
        // Group every 5 cues into a paragraph.
        cues.chunks(5).map(|c| c.join(" ")).collect::<Vec<_>>().join("\n\n")
    } else {
        raw.lines()
            .filter(|l| !is_otter_header(l))
            .collect::<Vec<_>>()
            .join("\n")
            .split("\n\n")
            .map(|p| p.split_whitespace().collect::<Vec<_>>().join(" "))
            .filter(|p| !p.is_empty() && !p.starts_with("Transcribed by"))
            .collect::<Vec<_>>()
            .join("\n\n")
    }
}

/// Otter .txt exports put lines like "Grammy  3:42" or "Speaker 1  1:02:13" above each block.
fn is_otter_header(line: &str) -> bool {
    let t = line.trim();
    if t.is_empty() || t.len() > 60 {
        return false;
    }
    let last = t.split_whitespace().last().unwrap_or("");
    let parts: Vec<&str> = last.split(':').collect();
    (2..=3).contains(&parts.len()) && parts.iter().all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
}

async fn upload_story(mp: Multipart) -> Response {
    let form = match read_form(mp).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    if let Err(r) = check_token(&form) {
        return r;
    }
    let title = form.get("title");
    if title.is_empty() {
        return error_page(StatusCode::BAD_REQUEST, "A title is required.");
    }

    // Transcript: pasted text wins; otherwise clean up the uploaded file.
    let mut transcript = form.get("transcript").replace("\r\n", "\n");
    let mut srt_path = None;
    if let Some(f) = form.files("transcript_file").next() {
        let raw = String::from_utf8_lossy(&f.bytes).replace("\r\n", "\n");
        if transcript.is_empty() {
            transcript = clean_transcript(&f.filename, &raw);
        }
        if matches!(extension(&f.filename).as_str(), "srt" | "vtt") {
            // Keep the timed version for "text follows the audio" later.
            match save_file(f, &["srt", "vtt"]) {
                Ok(p) => srt_path = Some(p),
                Err(r) => return r,
            }
        }
    }

    let audio_path = match form.files("audio").next().map(|f| save_file(f, AUDIO_EXT)) {
        Some(Ok(p)) => Some(p),
        Some(Err(r)) => return r,
        None => None,
    };
    // Length of the recording, for the editor. ffmpeg missing shouldn't block uploads.
    let duration = audio_path.as_ref().and_then(|p| audio::probe_duration(&media_dir().join(p)).ok());
    let sources = serde_json::to_string(&audio_path.iter().collect::<Vec<_>>()).unwrap_or("[]".into());
    let mut photo_paths = vec![];
    for f in form.files("photos") {
        match save_file(f, PHOTO_EXT) {
            Ok(p) => photo_paths.push(p),
            Err(r) => return r,
        }
    }
    let caption_text = form.get("captions");
    let captions: Vec<&str> = caption_text.lines().collect();
    let sort_order: i64 = form.get("sort_order").parse().unwrap_or(0);

    let result = (|| -> rusqlite::Result<()> {
        let mut conn = db();
        let tx = conn.transaction()?;
        let slug = unique_slug(&tx, &slugify(&title))?;
        tx.execute(
            "INSERT INTO stories (slug, title, chapter, era, audio_path, transcript, srt_path, sort_order,
                                  sources, original_path, duration)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?5, ?10)",
            params![slug, title, form.get("chapter"), form.get("era"), audio_path, transcript, srt_path, sort_order,
                    sources, duration],
        )?;
        let story_id = tx.last_insert_rowid();
        for (i, p) in photo_paths.iter().enumerate() {
            tx.execute(
                "INSERT INTO photos (story_id, path, caption, sort_order) VALUES (?1, ?2, ?3, ?4)",
                params![story_id, p, captions.get(i).map(|c| c.trim()).unwrap_or(""), i as i64],
            )?;
        }
        tx.commit()
    })();

    match result {
        Ok(()) => Redirect::to("/admin").into_response(),
        Err(e) => error_page(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn upload_book(mp: Multipart) -> Response {
    let form = match read_form(mp).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    if let Err(r) = check_token(&form) {
        return r;
    }
    let cover = match form.files("cover").next().map(|f| save_file(f, PHOTO_EXT)) {
        Some(Ok(p)) => Some(p),
        Some(Err(r)) => return r,
        None => None,
    };
    let conn = db();
    let set = |k: &str, v: &str| {
        conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![k, v],
        )
    };
    let dedication = form.get("dedication").replace("\r\n", "\n");
    let mut res = set("title", &form.get("title"))
        .and_then(|_| set("subtitle", &form.get("subtitle")))
        .and_then(|_| set("dedication", &dedication));
    if let Some(c) = &cover {
        res = res.and_then(|_| set("cover_path", c));
    }
    match res {
        Ok(_) => Redirect::to("/admin").into_response(),
        Err(e) => error_page(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

async fn delete_story(Path(id): Path<i64>, mp: Multipart) -> Response {
    let form = match read_form(mp).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    if let Err(r) = check_token(&form) {
        return r;
    }
    let result = (|| -> rusqlite::Result<Vec<String>> {
        let conn = db();
        let mut files: Vec<String> = conn
            .prepare("SELECT path FROM photos WHERE story_id = ?1")?
            .query_map([id], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let srt: Option<String> =
            conn.query_row("SELECT srt_path FROM stories WHERE id = ?1", [id], |r| r.get(0))?;
        let st = audio_state(&conn, id)?;
        files.extend(srt);
        files.extend(st.audio);
        files.extend(st.original);
        files.extend(st.sources);
        files.sort();
        files.dedup();
        conn.execute("DELETE FROM stories WHERE id = ?1", [id])?;
        Ok(files)
    })();
    match result {
        Ok(files) => {
            for f in files {
                let _ = std::fs::remove_file(media_dir().join(f));
            }
            Redirect::to("/admin").into_response()
        }
        Err(e) => error_page(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}

/// Add another recording to the end of a story (e.g. a second session).
async fn append_recording(Path(id): Path<i64>, mp: Multipart) -> Response {
    let form = match read_form(mp).await {
        Ok(f) => f,
        Err(r) => return r,
    };
    if let Err(r) = check_token(&form) {
        return r;
    }
    let Some(file) = form.files("audio").next() else {
        return error_page(StatusCode::BAD_REQUEST, "Choose a recording to add.");
    };
    let saved = match save_file(file, AUDIO_EXT) {
        Ok(p) => p,
        Err(r) => return r,
    };
    let result = (|| -> anyhow::Result<()> {
        let st = audio_state(&db(), id)?;
        let mut sources = st.sources.clone();
        sources.push(saved.clone());
        let paths: Vec<PathBuf> = sources.iter().map(|s| media_dir().join(s)).collect();
        let original = if sources.len() == 1 {
            saved.clone()
        } else {
            let name = format!("{}.m4a", unique_stem());
            audio::join_sources(&paths.iter().map(|p| p.as_path()).collect::<Vec<_>>(), &media_dir().join(&name))?;
            name
        };
        let duration = audio::probe_duration(&media_dir().join(&original))?;
        db().execute(
            "UPDATE stories SET sources = ?1, original_path = ?2, duration = ?3 WHERE id = ?4",
            params![serde_json::to_string(&sources)?, original, duration, id],
        )?;
        // Drop the previous joined file if it was one we made.
        if let Some(old) = st.original {
            if old != original && !sources.contains(&old) {
                let _ = std::fs::remove_file(media_dir().join(old));
            }
        }
        rerender(id)
    })();
    match result {
        Ok(()) => Redirect::to(&format!("/admin/story/{id}")).into_response(),
        Err(e) => error_page(StatusCode::INTERNAL_SERVER_ERROR, &e.to_string()),
    }
}
