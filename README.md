# QWL Commander

A lightweight terminal client for [QWLeague](https://qwleague.com). Queue for a QuakeWorld match, vote on maps, check the ladder and copy your personal ezQuake connect command from one keyboard-driven interface.

[Download for Windows x64](https://github.com/sopparus/qwl-commander/releases/latest/download/qwl.exe) · [Download for Linux x64](https://github.com/sopparus/qwl-commander/releases/latest/download/qwl-linux-x64) · [Releases and checksums](https://github.com/sopparus/qwl-commander/releases)

**Resource use** · QWL Commander v0.2.0 averaged **0.026% of one CPU core and 5.4 MiB RAM** over 20 seconds in a simulated active 4on4 match (WSL2, i7-1165G7, 88×26 terminal). We summed CPU time across both client threads and sampled RSS every 250 ms, excluding ezQuake and the terminal.

![Mode selection with Ranked 4on4 highlighted and seven players waiting in Europe](docs/modes.png)

## Quick start

1. On Windows, run `qwl.exe` in Windows Terminal. On Linux or WSL with glibc 2.39 or newer, run `chmod +x qwl-linux-x64` once, then `./qwl-linux-x64`.
2. Press **F2** to sign in, then **F3** for Discord. You can also use your QWLeague username or email and password.
3. Press **F3**, choose a mode and press **Enter** to queue. Press **Enter** again to accept when a match is found.
4. Vote with **P** and **B**. When the game server is ready, press **C** and paste the command into the ezQuake console. Use **V** to open team voice if available.

![Active 4on4 match showing the first map, DM3, and shortcuts for ezQuake and Discord](docs/match-room.png)

*The screenshots use sample data from a local match.*

Use a UTF-8 terminal with at least 68 columns and 18 rows. 80×24 or larger is recommended. The app reconnects to https://qwleague.com with your saved session, or starts as a guest. If the server cannot be reached at startup, it keeps trying the saved login. Choose `--dev` for dev.qwleague.com or `--local 8001` for a loopback development API. Use test credentials on local servers.

## Keyboard shortcuts

| Key | Action |
| --- | --- |
| F1 | Show keyboard help |
| F2 | Open sign-in or sign out. Inside sign-in press F3 for Discord, or enter a username/email and password |
| F3 | Play. Select a mode with ↑ ↓ and press Enter to find a match. Space marks multiple modes. X then Y cancels the search |
| F4 | Browse live games when signed in. C copies the QTV console command when a stream is available |
| F5 | Browse the full ladder. Use ← → for mode, Tab for continent and F3 to open Play |
| F6 | Browse all finished matches, newest first |
| ↑ ↓, PgUp, PgDn, Home, End | Move through a list. The ladder and match history load more rows as you pass the end of a page, and the title shows your position |
| F7 | Open the match room. Enter accepts a ready check. D and Y decline. P and B toggle map picks and bans |
| T | In F7 outside a match, test the local ready sound. Esc stops the preview |
| S | Preview a three-map spin in F7 when there is no live match |
| Space | During the map draw, reveal the entire series immediately or close the preview |
| C | In F7, copy the full private connect command with your match token and route. Paste it into the ezQuake console and press Enter |
| O | Open the full web report for a finished match from F7 |
| V | In F7, open the team voice channel in the Discord app when QWLeague provides the link |
| F8 | Measure and submit UDP pings when signed in and idle, or view the last readings during a search or match |
| F9 | Refresh the current page and match status |
| Ctrl+C, F10 or Q | Quit. The client stays signed in and tries to cancel its own waiting search. It does the same when the terminal window is closed. It never automatically declines a ready check or abandons a match |

Digits 1–9 also work. Esc closes a dialog or returns to the queue. Ctrl+U clears a login field. AltGr characters such as @ work in both login fields. The connect command contains a personal match token. Keep it private and clear it from your clipboard after use. Windows and WSL use clip.exe. Native Linux uses wl-copy or xclip.

## Finding a match

The top bar shows the total number of people searching worldwide. QWLeague reports counts for each queue and keeps player names private while searching. F3 opens Play. The Ranked and Quick Play rows show players searching on your home continent and the number of seats in a match. A full row does not guarantee a match as ping limits and skill also matter. The ladder's queue count follows the continent you are viewing. Actual searches use the account's home continent.

Press Enter for the highlighted mode. To search several modes, mark each with Space, including modes in both pools if desired. The right pane lists the modes that Enter will submit. Esc clears marks. Each person counts once in the worldwide total and once in each applicable row. During a search, the header shows elapsed time and the rows marked [>] are the modes the server reports. Press X then Y to cancel. A completed or aborted match is available with F7 and does not prevent a new search.

In the ladder, green W, red L and teal D indicate wins, losses and draws. The newest game comes first. The win rate counts decided games only.

This version covers solo matchmaking with the account's existing continent and ping cap. Set these on the website first. Party management and tournament vetoes still use the website. As in the web client there is one queue entry per account. Avoid simultaneous searches from two devices. The API cannot distinguish identical searches. If the connection drops during shutdown, check the queue on the website.

## Match report

At the end of a match, F7 shows the final score with your team first, each map’s result, and a scoreboard sorted by frags within each team. K and D are kills and deaths. The highlighted row is yours. Totals include each played map once. Unplayed deciders and maps awarded by forfeit add no stats. Points stay hidden during placement and in unrated games.

![A 2–1 victory with per-map scores, both teams, points and personal totals](docs/report.png)

Press **O** for the full QWLeague report, **F3** to play again or **Enter** to dismiss the result. If detailed stats are delayed, the client shows the session result and retries once. **F9** refreshes it manually.

## Ready sound

The ready alert is built into both downloads. It plays once when a new ready check requires your response. Press Enter to accept or D then Y to decline. Responding stops the sound. Press **F7** then **T** outside a match to test it. To override the built-in alert, put your own `ready.mp3` beside the executable.

Windows uses its built-in media API. Linux uses an installed mpg123, gst-play-1.0, ffplay or mpv. If no player starts or playback fails, the client uses the terminal bell. The embedded clip is written to a temporary file for playback and removed when the player closes.

Organ recording by SandroMaster Music, [Baseball / Hockey Charge Stadium Organ Theme](https://www.youtube.com/watch?v=vb19d08Lnec). Playback is local and requires no YouTube connection.

## Voting and the map wheel

Accept the ready check with Enter. Use ↑ and ↓ to choose a map and P to pick it or B to ban it. Repeat the same key on the same map to undo a vote while voting is open. The footer shows your allowances and the match panel shows the total number of votes cast.

After voting, the server sends the play order. The remaining map names rotate on colored wedges under a fixed pointer. Each spin stops on the next map in server order. A three-map mix gets three spins. The right pane keeps the revealed maps in order. Press Space to show all of them at once. C can copy the private command as soon as the server is ready, even mid-spin. Reopening an active match shows the full list immediately.

Use V when the Discord team voice shortcut appears. It opens your team's channel through the Discord desktop app and leaves the clipboard unchanged. The V shortcut requires a team channel and a linked Discord account. Both C and V work while the wheel spins.

Try F7 then S outside a match to preview DM3, E1M2 and DM2. This demo leaves your queue and votes unchanged.

## Discord sign-in

Press F2, then F3 (or Ctrl+D in the sign-in form). Complete Discord authorization in your default browser. If you meant to use an existing account and QWLeague asks you to register, stop and check which Discord account is signed in. Return to the terminal to see the result. Esc cancels the pending login.

The client uses QWLeague’s existing browser handoff with a random state and PKCE. The callback listens only on 127.0.0.1 for up to ten minutes. WSL needs localhost forwarding from the Windows browser to WSL. If the callback is unreachable, use the Windows executable.

## Saved sign-in

After sign-in the client saves only the two cookies for that API origin. The password is never saved. Windows uses Windows Credential Manager. Linux and WSL store the cookies unencrypted in a private file (0600) under `$XDG_STATE_HOME/qwleague-terminal` or `~/.local/state/qwleague-terminal` (0700). Windows and WSL keep separate sessions.

On startup the client checks the saved login with `/api/me`. A temporary connection failure leaves it on disk. A 401 clears the expired login. Use F2 and confirm with Y to sign out and remove the saved login, especially on a shared machine.

## UDP measurements

F8 labels each ping target by type. **Game** is a QWL game server. **Proxy** is an external qwfwd relay that can route traffic to a game server. The client gets both lists from QWLeague. Measuring a proxy sends it UDP packets, and using it routes game traffic through its operator. See [QWLeague privacy](https://qwleague.com/privacy).

The first join measures the game and proxy endpoints supplied by the selected QWLeague API for the home continent. F8 repeats this on demand. The client reuses its own successful readings for up to one hour. It sends native QuakeWorld A2A_PING datagrams directly to qwfwd and times the matching A2A_ACK with a monotonic clock. DNS resolution and socket setup are outside the timed interval. A missed reply triggers a change of source port to isolate late packets.

Each endpoint gets one warm-up and nine counted samples. Five replies are required for a median. Measurements use the existing /api/pings contract. If every endpoint fails the client keeps previous server data and stops the join. The ping view shows measured values before server-side clamping. The matchmaker also considers proxy routes and the player's cap.

## Build and test

From this directory, with a current stable Rust toolchain, C compiler and CMake installed, run the following commands.

```sh
cargo test --locked
cargo clippy --locked --all-targets -- -D warnings
cargo build --locked --release
./target/release/qwl
```

For Windows cross-compilation from Linux, install MinGW-w64 and the Rust target x86_64-pc-windows-gnu. Run `cargo build --locked --release --target x86_64-pc-windows-gnu`.

Queue counts refresh every 5 seconds on Play or while searching, and every 15 seconds elsewhere. Live games refresh every 5 seconds and results and standings every minute while visible. Signed-in heartbeats run every 10 seconds when idle and every 3 seconds while searching or in a match. The UI sleeps between events and writes changed lines only.
