# Valorant Overseer

![Valorant Overseer, every player in your VALORANT match ranked before round one, beside the board with both teams' ranks, peak ranks and K/D](docs/assets/banner.webp)

Valorant Overseer is a match tracker for VALORANT on Windows that runs entirely
on your PC. It shows all ten players in your match with their rank, peak rank,
K/D and win rate, who queued together, whether an account looks like a smurf,
and what each enemy will likely buy in the opening rounds of a half. Its
Tendencies section sets each player's habits against others on the same agent
at about the same rank. It also keeps your match history, has a lineup planner
with clips for every map, puts an overlay over the game in agent select, and
can hide you from your friends in Riot chat.

**[Download Valorant Overseer for Windows](https://github.com/SomethingObvious/Valorant-Overseer/releases/latest)**

There's more on the [Valorant Overseer site](https://somethingobvious.github.io/Valorant-Overseer/).

## Screenshots

![The Overseer board in round two of a VALORANT match, with each player's rank, peak rank and K/D, and the gun each enemy will likely buy](docs/assets/shots/board-1600.webp)

![Overseer in agent select, with your team's ranks, a duo and the rank ladder of plates](docs/assets/shots/pregame-1600.webp)

![The Overseer overlay over VALORANT in agent select](docs/assets/shots/overlay-full.webp)

![Overseer's match history with a game opened to its scoreboard](docs/assets/shots/history-1600.webp)

![Overseer's lineup planner on Haven](docs/assets/shots/lineups-1600.webp)

## What It Shows

As soon as agent select opens, a small overlay sits over the game with your
team's ranks, peaks, K/D, recent form and parties. Until someone locks in,
their row lists the three agents they play most. `Ctrl+Alt+O`, or any key or
mouse button you set in Settings, shows or hides it, and it goes away once the
match loads.

When the match loads, the whole lobby goes on one board with each player's
rank, peak rank, K/D, headshot rate, win rate, level, RR and last five games.
The other team sits on top under a red band, because they are the five you
cannot see in game, and your team sits under a teal one. A tab down the side
joins players who queued together. Press `?` for a Help screen that explains
every colour and mark on the board, along with every key.

In the first two rounds of each half, each enemy row leads with a blue chip
for what they will likely buy. On a pistol round it leans on the agent they
locked, and on the round after it depends on who won the pistol. Rest on the
chip for the rounds behind it and the next most likely gun.

Rest the pointer on a player and the panel beside the board opens on their
card, with their rank, their form, the agents they main and who they play with
most. An account that looks like a smurf is flagged Worth a Look with the
reasons beside it. Further down are their K/D per match and their kills by
weapon. If you have met them before, the panel counts how those games went and
shows the last one. Notes and tags you leave on a player come back the next
time you meet them.

Under their stats, Tendencies sets the player's recent games against other
players on the same agent in the same rank band. It names their pace, like
Aggressive, and up to two habits that stand out, each on a curve of those
peers with a tip for playing against it. It also guesses what they will buy on
this kind of round. Games and Within in Settings pick how many recent games
each row reads (5, 10 or 20) and how old they can be.

Under the board, a ladder lays the lobby's ranks out with your team below it
and the other team above. Your session's RR keeps count of the night beneath
it.

While you wait for a match, the window shows how your last one compares with
your average, the RR from each game in your session, about how many wins the
next rank is away, and your cached Accessory Shop, Daily Shop, and Night Market
(refreshed once per rotation when the Riot Client is signed in).

Your match history shows each game's score, your K/D/A, your ACS, and the RR
you won or lost, with your last 20 results along the top. Open a game to see
how it compares with your average, your ability casts set against peers on the
same agent and rank, and the full scoreboard with ADR, headshot rate, KAST, and
first bloods for all ten players.

The lineup planner covers every map. Drag from where you stand to where the
ability ends up, pick the agent and the ability, and add a clip from a YouTube
link or a video of your own, trimmed in the app. You can draw on the map,
measure distances in metres, check a turret's line of sight, share a map's
lineups as a code to paste in chat, or export and import your full lineup
library as a zip archive.

Appear Offline hides you from your friends in Riot chat without changing
anything in the game. It restarts the Riot Client and VALORANT to do it, so
finish your match first.

## How It Works

Overseer reads your match from the Riot Client's own local API, which is the
one the client uses to show your party, and asks Riot's servers for the recent
games of the players in it. It does not read the game's memory, and it never
clicks, types or locks in an agent.

There is no account, no server of its own and no tracking. Agent and map art
comes from valorant-api.com, and nothing about you is sent there. Appear
Offline also gets a certificate from mln.cx and goes through Riot's config and
chat servers, and a clip from a link downloads from that site. Discord Status
is off until you turn it on, and then your Discord profile shows your mode,
map, score and agent. Once a day Overseer asks GitHub which version is newest,
and Look for Updates in Settings turns that off. It never downloads or
installs anything by itself. Your notes, lineups and history stay in the
install folder, and Your Data in Settings opens it.

The window draws nothing while you leave it alone, and asks Windows for the
integrated GPU so VALORANT keeps the faster one.

Tendencies works from the same recent games and a 1 MB file of peer statistics
that ships with the app, so it does not crawl anyone else's history. That
baseline was sampled through one account, which means its percentiles describe
that sample and not every ranked player.

Keep in Settings holds your party's games on disk for 7, 14 or 30 days, so a
restart does not ask Riot for them again. It keeps at most 400 matches or 64
MiB and drops the oldest first. Who you have met is kept for every matchmade
game up to 50 MB, and Clear Who You've Met in Settings empties it.

## Installing

Overseer runs on Windows 10 and 11. Download `Valorant-Overseer-Setup.exe`,
open it and pick your region. It installs into
`AppData\Local\Programs\Valorant Overseer` and does not need admin rights. If
Windows says it protected your PC, click More info, then Run anyway.

Overseer runs on Python 3.13. Setup installs it from python.org for your
Windows account if the version it needs is not there, which updates an older
3.13 on that account. Overseer stops working if you remove that Python, and
uninstalling Overseer leaves it in place.

Then open VALORANT and join a lobby. It uninstalls from Settings > Apps.

A light at the right of the footer is green when you are up to date and yellow
when a new version is out. The new version's setup updates in place and keeps
your region, lineups, notes and settings, and running it again repairs an
install.

Lineup clips need yt-dlp and FFmpeg. Setup installs them with winget, and
Update Clip Tools in settings updates them when a link stops downloading.

## Notice

Valorant Overseer is not made or endorsed by Riot Games. It never touches the
game, but whether third-party tools are allowed is Riot's call, so it cannot
promise anything about bans either way.

`crates/README.md` covers working on the code.

## Licence

Overseer is under the [PolyForm Strict License 1.0.0](LICENSE.md). You can use
it for anything noncommercial, but you cannot sell it, use it in a business,
share copies of it, or publish a changed version of it.
