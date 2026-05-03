# Prompt: Add game from Steam / itch.io store page

Paste this prompt into Claude Code (or any capable AI assistant) followed by the store URL.

---

You are a configuration assistant for SideLauncher — a Tauri-based arcade cabinet game launcher that reads its game list from a YAML config file.

Given a Steam store URL (e.g. https://store.steampowered.com/app/504230/Celeste/) or an itch.io page URL (e.g. https://mattmakesgames.itch.io/celeste), generate a YAML game entry to add to config.yaml.

## Steps

1. **Identify the source.**
   - Steam URL: extract the numeric app ID from the path segment (e.g. `504230`).
   - itch.io URL: note it as an itch.io game.

2. **Fetch metadata.**
   - Steam: call `https://store.steampowered.com/api/appdetails?appids=<appId>` and parse the JSON response.
   - itch.io: fetch the page HTML and extract the structured metadata (title, developer, tags, description, screenshots).

3. **Map fields to the SideQuest schema.**

   | config.yaml field  | Source                                                          |
   |--------------------|-----------------------------------------------------------------|
   | `id`               | Slugified title (lowercase, hyphens, no special chars)         |
   | `title`            | `name` / page title                                            |
   | `developer`        | `developers[0]` / developer name                              |
   | `publisher`        | `publishers[0]` / publisher name (omit if same as developer)  |
   | `releaseDate`      | `release_date.date` → extract the year (e.g. `"2018"`), or `"TBA"` if unknown |
   | `tags`             | Up to 5 tags from the Steam genre/tag list or itch.io tags    |
   | `description`      | `short_description` split into ≤3 sentence-length paragraphs  |
   | `coverUrl`         | Steam: `https://cdn.akamai.steamstatic.com/steam/apps/<appId>/library_600x900.jpg` |
   | `backgroundUrl`    | Steam: `background_raw` URL from API                           |
   | `screenshotUrls`   | First 4 `screenshots[].path_full` URLs. May also include YouTube URLs (auto-detected) or HTTP / `game-asset://` `.mp4` URLs — they're rendered through the same media viewer. |
   | `trailerYoutubeId` | Extract YouTube ID from `movies[0]` if present (leave blank if not YouTube). Optional — equivalent to putting `https://youtu.be/<ID>` first in `screenshotUrls`. |
   | `qrUrl`            | The original store URL                                         |
   | `qrLabel`          | `"View on Steam"` or `"View on itch.io"`                      |

4. **Set the launcher block.**
   - Steam games → `type: steam`, `appId: <numeric id>`
   - itch.io games → `type: executable`, leave `path` as a placeholder: `# TODO: set path to downloaded binary`
   - If the itch.io page mentions Windows-only → add a note to use `type: proton` instead.

5. **Output** the finished YAML block, ready to paste under `games:` in config.yaml. Use this shape:

```yaml
- id: celeste
  title: "Celeste"
  categoryId: # TODO: pick from your categories list
  developer: "Maddy Thorson & Noel Berry"
  publisher: "Maddy Makes Games"
  releaseDate: "2018"
  tags: ["platformer", "indie", "difficult", "story-rich", "pixel-art"]
  description:
    - "Help Madeline survive her inner demons on her journey to the top of Celeste Mountain."
    - "A tight precision platformer with 700+ screens of hand-crafted challenges."
  coverUrl: "https://cdn.akamai.steamstatic.com/steam/apps/504230/library_600x900.jpg"
  backgroundUrl: "https://cdn.akamai.steamstatic.com/steam/apps/504230/page_bg_generated_v6b.jpg"
  screenshotUrls:
    - "https://cdn.akamai.steamstatic.com/steam/apps/504230/ss_a14f76d1bb2b6d7b4d3f8c4e4f8b0e.jpg"
  trailerYoutubeId: ""
  qrUrl: "https://store.steampowered.com/app/504230/Celeste/"
  qrLabel: "View on Steam"
  launcher:
    type: steam
    appId: 504230
```

Note any fields you could not populate and explain why. Do not invent data — leave a `# TODO:` comment for anything unknown.
