# CLI

Use the `bspot-tui` executable from the [source build](../README.md#run-from-this-checkout). The shorter `bspot` command belongs to a different program. Linked upstream guides use different paths and commands.

```bash
bspot-tui [OPTIONS] [SUBCOMMAND]
```

Running `bspot-tui` with no subcommand starts the terminal UI. `bspot-tui --help` and `bspot-tui <subcommand> --help` list every flag.

## Top-level flags

| Flag | Purpose |
| --- | --- |
| `-t, --tick-rate <MS>` | UI tick rate, 1 to 999 ms |
| `-c, --config <PATH>` | Use another config file |
| `--reconfigure-auth` | Forget the cached Spotify login and log in again |
| `--completions <SHELL>` | Print shell completions: `bash`, `zsh`, `fish`, `powershell` or `elvish` |
| `--play-file <PATH>` | Play a local audio file at startup (local-files builds) |
| `--debug` | Verbose logging for a bug report, see [Logging](configuration.md#logging) |
| `-U, --no-update` | Accepted for compatibility in self-update builds. No automatic updates run. |

## Output format

`--format` (on `playback`, `play`, `list` and `search`) takes these placeholders: `%a` artist, `%b` album, `%p` playlist, `%t` track, `%h` show, `%u` URI, `%f` flags, `%s` status, `%v` volume, `%d` device, `%r` progress.

## `playback` (alias `pb`)

Control playback on the active device. With no flag it prints the status.

| Flag | Purpose |
| --- | --- |
| `-d, --device <NAME>` | Target a device by name |
| `-t, --toggle` | Pause or resume |
| `-s, --status` | Print the playback status |
| `--share-track` / `--share-album` | Print the URL of the current track or album (use alone) |
| `--transfer <NAME>` | Move playback to another device |
| `--like` / `--dislike` | Like or unlike the current track |
| `--shuffle` | Toggle shuffle |
| `--repeat` | Cycle the repeat mode |
| `-n, --next` | Next track (repeat the flag to skip more) |
| `-p, --previous` | Previous track (twice goes to the actual previous track) |
| `--seek <±SECONDS>` | Seek relative (`+10`, `-10`) or absolute (`10`) |
| `-v, --volume <0-100>` | Set the volume |

`--next` and `--previous` cannot be combined with other flags.

```bash
bspot-tui pb --toggle
bspot-tui pb --volume 60
```

## `play` (alias `p`)

Play a Spotify URI, or search by name and play the first match. Give exactly one of `--uri` or `--name`.

| Flag | Purpose |
| --- | --- |
| `-u, --uri <URI>` | A `spotify:track:`, `album:`, `artist:`, `playlist:` or `show:` URI |
| `-n, --name <NAME>` | Search and play the first match; needs one type flag below |
| `-b, --album` / `-a, --artist` / `-t, --track` / `-w, --show` / `-p, --playlist` | What to search for |
| `-q, --queue` | Queue the track instead of playing it (tracks only) |
| `-r, --random` | Play a random track (playlists only) |
| `-d, --device <NAME>` | Target a device by name |

```bash
bspot-tui play --track --name "bohemian rhapsody"
bspot-tui play --playlist --name "Your Playlist" --random
```

## `list` (alias `l`)

| Flag | Purpose |
| --- | --- |
| `-d, --devices` | List devices |
| `-p, --playlists` | List your playlists |
| `--liked` | List your liked songs |
| `--playlist-tracks <URI>` | List the tracks of a playlist, given its `spotify:playlist:` URI or `open.spotify.com/playlist/` link |
| `--limit <N>` | Maximum results: 1-50, or any number of tracks with `--playlist-tracks` |

With `--playlist-tracks`, every track of the playlist is listed unless `--limit` stops it earlier, and the default format is `%t - %a (%u)`. A playlist episode fills `%t` with its name and `%h` with its show.

```bash
bspot-tui list --liked --limit 50
bspot-tui list --playlist-tracks spotify:playlist:37i9dQZF1DXcBWIGoYBM5M --format '%t - %a'
bspot-tui list --playlist-tracks "https://open.spotify.com/playlist/37i9dQZF1DXcBWIGoYBM5M?si=abc" --limit 20
```

## `search` (alias `s`)

```bash
bspot-tui search "daft punk" --artists --limit 10
```

| Flag | Purpose |
| --- | --- |
| `<SEARCH>` | The query |
| `-b, --albums` / `-a, --artists` / `-p, --playlists` / `-t, --tracks` / `-w, --shows` | What to search |
| `--limit <1-10>` | Maximum results |

## `sync`

Sync the linked playlists across sources (see [Playlist sync](playlist-sync.md)). It needs no Spotify device and exits non-zero when the sync fails.

| Flag | Purpose |
| --- | --- |
| `--link <NAME>` | Only the link with this master playlist name or id |
| `--dry-run` | Report what would change, write nothing |

## `history recap`

Make a shareable HTML recap from your local listening history.

```bash
bspot-tui history recap --period 30d --output recap.html
```

| Flag | Purpose |
| --- | --- |
| `--period <PERIOD>` | `7d`, `30d` (default), `month`, `year` or `all` |
| `-o, --output <PATH>` | Output file (default `bspot-recap.html`) |

For the covers on the share card, bspot sends the title and the artist of two top tracks to Apple's iTunes search when it makes the recap: the top track of the period you asked for, and the top track of the other period on the card (All Time, or Last 30 Days for an All Time recap). Without a network, the card keeps a placeholder.

## `mcp`

Build with `mcp-server`, set `behavior.mcp_enabled: true` in the private `bspot-tui/config.yml` and restart `bspot-tui`. Use `bspot-tui mcp status` to check readiness (`--json` for machine-readable output); it exits non-zero when not ready. Configure the client to launch the absolute path to `bspot-tui` with argument `mcp`. This starts a stdio server, not a status check. Only grant access to trusted clients: they can control playback and read listening history.

## `plugin`

Install and manage Lua plugins (needs `git`). See [Scripting](scripting.md).

```bash
bspot-tui plugin add owner/repo [--force]   # or a full git URL
bspot-tui plugin list                       # alias: ls
bspot-tui plugin remove <NAME>              # alias: rm
bspot-tui plugin update [NAME]
bspot-tui plugin new <NAME> [--force]
```

## `update`

With the `self-update` feature, `bspot-tui update` and `bspot-tui update --install` both exit with rebuild instructions. Neither queries nor installs releases. Rebuild in the fork checkout with the features you use, for example:

```bash
cargo build --locked --bin bspot-tui --features cover-art,audio-viz
```
