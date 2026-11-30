# Digital Heirloom

A private family website that shows a grandparent's recorded stories as a book. Each story has a photo with a play button and the transcript on the facing page. On a computer or tablet the pages turn; on a phone you see one page at a time.

It's one Rust crate. The browser side and the server side are both built with Dioxus 0.7 fullstack, and the data lives in SQLite.

## Run it locally

You need Rust, the wasm target, the Dioxus CLI, and **ffmpeg** (for audio editing; `winget install ffmpeg` on Windows):

```sh
rustup target add wasm32-unknown-unknown
cargo install dioxus-cli --version 0.7.10 --locked
```

Then start it:

```sh
ADMIN_TOKEN=pick-a-long-secret dx serve --platform web
```

(On Windows PowerShell: `$env:ADMIN_TOKEN="pick-a-long-secret"; dx serve --platform web`)

- `http://localhost:8080`: the book
- `http://localhost:8080/admin`: add stories, set the cover and dedication
- `http://localhost:8080/s/<slug>`: a single story. These links don't change, so a printed QR code can point at them later.

Recordings and photos are saved in `data/media/` and everything else in `data/stories.db`. To use a different folder, set `DATA_DIR`.

## Adding a story

1. In Otter, export the recording's audio, plus the transcript as **.txt** or **.srt**. Keep the .srt if you can, because the timestamps will let the text follow along with the audio later.
2. Go to `/admin` → **Add a story**. Fill in the title, life chapter (for example "Childhood") and year, then attach the audio, transcript and photos. The first photo becomes the main one.
3. Stories appear in the book in the order you give them.

Uploading an Otter .txt strips the "Speaker 0:00" lines automatically. Text you paste into the box is used exactly as typed.

## Editing a story's audio and photo cues

In `/admin`, click **Edit audio & cues** next to a story. Enter the admin token once per browser tab.

**1. Clean up the recording**
- Play the original. Press **Cut starts here** and **Cut ends here** around anything you want to remove: your questions, false starts, a stutter that makes a sentence hard to follow. You can fine-tune each cut to a tenth of a second in the table.
- Tick **Clean up the sound** to reduce hiss and hum and make the volume even. The cleanup is deliberately mild.
- Press **Save audio**. The server makes a new file with 30 ms crossfades at each cut so the joins don't click. **The original is never changed**, so you can remove a cut and save again.
- **Add another recording** joins a second session onto the end of the story.

**2. Photo cues**
- Play the finished audio and pause where the picture should change. Pick a photo, drag a box on it, then choose:
  - **Zoom to box**: slowly pans and zooms to that area.
  - **Circle in box**: draws a circle, with an optional name and spotlight (everything else dims).
  - **Whole photo**: zooms back out and clears the circles.
- The preview shows exactly what the family will see at the current moment.
- Cue times are stored against the original recording, so if you change the cuts later the cues stay in sync.

## Viewer features

- A hardcover front: the book opens on a cloth cover with the title stamped in gold, then the dedication, then the contents.
- Click a page, use the buttons or press ← → to turn pages. Clicking a title in the contents jumps to that story.
- Five themes: Classic, Heirloom, Modern, Night and Large Print.
- Text-size and playback-speed controls. Each browser remembers its own settings.
- Starting one story pauses any other that's playing.
- Once a story starts playing, its photo cues run automatically. Before that, family members can browse the photos themselves.

## Before you put it online

Phase 1 has **no family login**: anyone who has the URL can view the book. Keep it on your own computer or local network until the magic-link login (phase 3) is built. The admin forms are protected only by `ADMIN_TOKEN`.

## Tests

```sh
cargo test --features server
```

These check the time math that keeps cues in sync after cuts.

## Build for deployment

```sh
dx bundle --platform web --release
```

That produces one server binary plus a `public/` folder. Run it with `ADMIN_TOKEN` set and `DATA_DIR` pointing at a persistent volume (on Fly.io, mount a volume at `/data` and set `DATA_DIR=/data`). The server needs `ffmpeg` and `ffprobe` installed (add `ffmpeg` to the Docker image).

## What's next

1. ~~Upload page, book view, cover, themes~~
2. ~~Audio cuts, cleanup, joining recordings; zoom/circle/spotlight cues~~
3. Edit a story's text and photos after uploading, and drag to reorder
4. Magic-link family login (Resend or Postmark), then deploy to Fly.io
5. Text that follows the audio using the saved .srt
5. Reactions and "Ask Grammy about this", search, "listen straight through", export everything as a zip
