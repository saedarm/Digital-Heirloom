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

## Family password

Set `FAMILY_PASSWORD` and the whole site, including the audio, photos and admin pages, asks for that password once per device, then stays signed in for a year. Changing the password signs everyone out. When it isn't set (handy locally), anyone with the address can view the book.

## Tests

```sh
cargo test --features server
```

These check the time math that keeps cues in sync after cuts.

## Deploy to Fly.io

The repo includes a `Dockerfile` (builds with the Dioxus CLI and adds ffmpeg) and a `fly.toml` (Chicago region, a 512 MB machine that sleeps when idle, and a volume mounted at `/data` for recordings, photos and the database).

```powershell
# 1. Install the Fly CLI and sign in
iwr https://fly.io/install.ps1 -useb | iex
fly auth login

# 2. Create the app from fly.toml (pick a unique name when asked; don't deploy yet)
fly launch --no-deploy --copy-config

# 3. Create the storage volume (3 GB holds many hours of audio and photos)
fly volumes create heirloom_data --size 3 --region ord

# 4. Set the two passwords (not stored in the repo)
fly secrets set ADMIN_TOKEN="long-admin-secret" FAMILY_PASSWORD="something the family can type"

# 5. Build and deploy (the first build takes ~10 minutes)
fly deploy

# 6. Make sure there's exactly one machine (the volume can only attach to one)
fly scale count 1
```

Then open `https://<your-app>.fly.dev`. To update the site later, push your changes and run `fly deploy` again; the data on the volume stays.

Backups: Fly snapshots volumes daily and keeps them for a few days (`fly volumes snapshots list`). For your own copy, run `fly ssh sftp shell` and `get` the files in `/data`.

## What's next

1. ~~Upload page, book view, cover, themes~~
2. ~~Audio cuts, cleanup, joining recordings; zoom/circle/spotlight cues~~
3. Edit a story's text and photos after uploading, and drag to reorder
4. ~~Family password and Fly.io deploy~~ (per-person magic-link login later, if wanted)
5. Text that follows the audio using the saved .srt
5. Reactions and "Ask Grammy about this", search, "listen straight through", export everything as a zip
