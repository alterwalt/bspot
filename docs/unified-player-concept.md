# Unified player concept

**Roadmap reference.** The name, application boundaries and implementation order remain open. The current bspot Library work and the Spotify data tools can proceed independently.

## The listening experience

Start a long YouTube interview on a phone and leave the earbuds paired to it. Open the terminal on a laptop. The interview is already there, at the right position. Seek, change speed or queue another video from the keyboard. Pause from the earbuds and see the change on the laptop. Close the terminal and walk away with the phone still playing.

When a bigger screen would help, explicitly move the interview to a local mpv window. The phone can then become the remote.

## Shared controls and device selection

Keep four things separate in the interface and in tests.

| Question | Example |
| --- | --- |
| What am I browsing? | A channel’s videos |
| What have I selected? | The next interview |
| What is playing? | The current interview, 38 minutes in |
| Which device will receive this command? | The phone |

Show the device beside the transport and indicate which queue an addition will affect. Inspecting a device must leave playback alone. If the target session changes between selection and dispatch, refresh the controls before accepting another command. Undo belongs to the session and queue entries that received the original addition.

Keep the same basic gestures wherever they make sense. Single click selects, double left click or Enter plays once, and right click or `\` enqueues. Opening an artist, expanding a release or previewing a chapter should never start playback.

Keep each library familiar. Spotify can open an artist’s discography by date, switch to Popular or Frequent when data permits, and preserve each edition’s URI. YouTube can organize channels, subscriptions, videos, playlists, chapters and history.

## Android companion and desktop playback

Explore a standalone Android player that can also control a paired desktop. Start with an active phone session. Opening a shared link, playing in the background and controlling a laptop from the phone are separate capabilities to test.

| Destination | Proposed behavior |
| --- | --- |
| Spotify Connect | Use the selected Spotify device’s reported playback state and supported actions. |
| YouTube on Android | The phone resolves the video ID, plays the stream and owns its queue. The terminal can attach and detach. |
| YouTube on desktop | Browse and control from the terminal. Show video in a native mpv window. Keep [mpv IPC](https://mpv.io/manual/stable/#json-ipc) on a private local socket. |

A paired device reports its session, item, position, speed, playback state, queue and supported commands. Changes from the phone, keyboard and earbuds all count. Show disconnected state as unknown. Refresh from the player on reconnect and discard stale commands. Losing contact must never start a second copy.

For a first transfer, use one seekable video.

1. Prepare the destination paused and confirm it can seek. If preparation fails, leave the source playing.
2. Pause the source, capture its final position and start the destination there.
3. If confirmation is lost, check both players before resuming either. Show where the remaining queue lives. Leave queue migration and live streams for separate decisions.

## Audiobookshelf

Start with **Continue Listening** for audiobooks and podcasts. Explore browsing by author, series or podcast, chapter and episode navigation, playback speed and a sleep timer.

The live device reports what is playing now. The saved listening position determines where to resume after every player has closed. Investigate how [Audiobookshelf](https://github.com/advplyr/audiobookshelf) records progress and resolves competing updates before choosing a sync strategy.

**Test a deliberate rewind.** Pause a book on the phone at 42:00. Resume on the laptop, rewind to 41:00 and stop. Deliver a delayed phone update for 42:00. Reopening the book should start at 41:00. Choosing the furthest position would lose the listener’s decision.

## First experiment and open decisions

Try a YouTube-only controller with a simulated phone. Demonstrate uninterrupted browsing, an earbud pause, reconnection and a failed transfer. Then try local mpv and an active Android player. Compare power use with the same video, resolution and hardware.

- Would independent clients with familiar controls and a device picker suffice? Before combining services, review the [Spotify Developer Policy](https://developer.spotify.com/policy), particularly section III.5.
- Which capabilities actually need a common protocol? Test pairing, authorization and revocation separately from network reachability. Keep service credentials on the device that uses them.
- Investigate [NewPlayer](https://teamnewpipe.github.io/NewPlayer/new-player/net.newpipe.newplayer/-new-player/index.html) and [Android background playback](https://developer.android.com/media/media3/session/background-playback). Use [TubeTUI’s mpv controller](https://github.com/polblancoo/tubetui/blob/1063432ca82573b69ec478ca2bb45c05a21f6b6e/src/player.rs) as a design reference. Review licensing before reusing code.

## Connections to bspot

Start with the existing [source capabilities](../src/core/source.rs), [queue routing](../src/infra/queue/mod.rs) and [optional YouTube source](../src/infra/youtube/mod.rs). Keep Spotify data queries separate from device control. A second working client can show which behavior is worth sharing.

Related issues cover [stale Connect updates](https://github.com/alterwalt/bspot/issues/2), [Player layout](https://github.com/alterwalt/bspot/issues/4), [Library actions](https://github.com/alterwalt/bspot/issues/7), [queue undo](https://github.com/alterwalt/bspot/issues/8), [the artist browser](https://github.com/alterwalt/bspot/issues/12) and [Spotify data tools](https://github.com/alterwalt/bspot/issues/13).
