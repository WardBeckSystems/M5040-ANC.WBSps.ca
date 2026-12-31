# Test: ANC

## Automated test

From a clone of this repository alone: `node test/run.mjs` (it fetches the shell that
[module-interface.json](module-interface.json) names and writes `test/results/`; the guide is "Test a module" in the XTM's
[docs/SDK.md](https://github.com/WardBeckSystems/XTM.WBSps.ca/blob/main/docs/SDK.md#test-a-module)).

Run this command in the XTM ([XTM.WBSps.ca](https://github.com/WardBeckSystems/XTM.WBSps.ca)):

```sh
node tools/module-test.mjs ANC.WBSps.ca
```

The command uses [test/module-test.json](test/module-test.json). It checks these items:

| Check | What it checks |
|---|---|
| `cargo test -p wbs-anc` | The RFC 8331 round trip. A flipped bit is found. The RTP header round trip. Drop-frame timecode. The CDP round trip and a caption row. The TC100 LTC word as ATC. The SDP rate and group. A generator frame that the receiver reads back. Each ART frame is two rows of 608-safe characters. Only a sender on (`gen.enable`, `chat.enable`, a chat line) is a start. The devices list (M5040G, M5040R, M5040T). A chat line is a record of metadata fields (format byte, SENDER, SEQ, TIME, NAME, TEXT, byte for byte) and round-trips with UTF-8. A record built by hand with fields in another order and an unknown tag decodes; another format, a missing SENDER or SEQ, a number field of the wrong length, a field past the end and slice 1's plain UDW do not. The 255-byte cap on a character. Repeats (by sender and sequence) and presence packets are not new lines, and a line is stamped with the sender's TIME. A seat that keeps one sender shows only that person's lines. A seat is set by an ANC address (`group[:port]`, `/<sender>`) or a flow pointer (`mxl:<flow id>`), in either case, and gives the same address back; NONE empties it; a bad port, an empty flow id, a bad sender and an unheard key are refused. A line that two seats hear, or my own line heard back, is kept once. A line repeats ten times, then presence. A seat survives the save and the load. The log line and the transcript file (with the sender, the time and when it was heard). Lines older than 30 days are removed from the transcript file and from memory; newer lines and rows that cannot be dated stay. Old lines also leave the panels' histories and the M5040R's log. The chat thread removes old lines when it starts. A clock that jumped removes nothing: a year ahead, back, or with no removal known, the lines stay until the clock has run evenly for one hour (a sleep starts the hour again), and the time of the last removal is kept in `anc-chat.clock`. An append and a rewrite wait for one lock; a rewrite replaces the file and never writes into it, a rewrite that fails keeps the old file, and no line is lost when lines arrive during rewrites. A line sent on loopback is heard once on a seat, with its sender, sequence and time. An MXL grain is the RFC 8331 payload from its Length field (a 4096-byte grain reads the same, and a 50 / 01 packet in it is no chat line). Through an in-memory MXL SDK: my line goes to my flow with its label, a seat on that flow starts at the head, hears a line once (not its repeat), a network seat's frames go to its own flow, an MXL seat is not written again, and MXL off writes nothing. Without libmxl nothing is written and `mxl_on` is false. An MXL seat and the MXL setting survive the save and the load, and an old anc.json turns MXL on. |
| `cargo test -p wbs-captions` | A phrase has the time that it was said; silence and a click give nothing; long speech is cut at a quiet place and nothing is lost; the change to 16 kHz keeps the level at 44.1, 48 and 96 kHz; the rows are max. 32 characters, in time, and go after five minutes; a row's ANC record goes out five times with its time and comes back as a reception, and its CEA-608 pairs spell it; what Whisper repeats is said once; the schemas and the POST body. |
| `WBS_WHISPER=<model folder> WBS_SPEECH=<16 kHz mono 16-bit wav> cargo test --release -p wbs-captions -- --ignored --nocapture` | The real model on real speech, its time for each size of phrase, and that the decoder with a memory gives candle's scores (not automatic: it needs the 290 MB model) |
| `WBS_MXL_SO=$PWD/MXL-SDK/build/Linux-Clang-Release/lib/libmxl.so cargo test -p wbs-mxl-sdk` (in the Tap) | Through libmxl itself: an ANC grain written into a `video/smpte291` data flow (its flow_def, its fixed id, the flow listed) is read back, cut to its Length, after the head only. It skips when libmxl does not load. |
| The XTM, headless, on CAPTIONING → ANC | 4 modules (M5040G, M5040R, M5040T, M5040C): one `.anc-gen`, one `.anc-rx`, one `.anc-chat` with six `.anc-seat` rows, the MXL key, the SEAT ring and one picked row |
| The XTM, headless, on CAPTIONING → SCTE | 4 modules show (M5041S, M5041T, M5041P, M5041B) and M5041R is in the rack: 9 knobs, 24 square push buttons, one large red AD START, 13 silkscreen headings |
| `GET /api/anc` (only when the Tap answers) | The keys `gen`, `rx`, `chat`, `sources` |
| `GET /api/captions` (only when the Tap answers) | The keys `enable`, `state`, `rows` |
| `cargo test -p wbs-anc-wire`, `cargo test -p wbs-speech` | The wire format library and the speech library |
| `cargo test -p wbs-anc-wire --test scte104` | SCTE 104: the 22 sample captures of wireshark-scte (MIT licence) read and written again byte for byte, every operation there and back, split messages (whole, a part missing, never finished, too long), a connection cut into messages wherever the bytes break, timestamps, and every capture cut at each length and with each byte changed, without a panic |
| `cargo test -p wbs-anc scte` | The judge (20000 events in a memory of 1024, timestamps, the operations beside a splice), the generators' additions (each one sent beside its order and read back; each wrong one refused with nothing sent; a message over one packet refused), and SCTE 104 over TCP on the loopback address and a free port: `init_request`, `alive_request`, orders and their results, connections over the limit, a message over the limit, a silent connection, noise, no connection that opens by itself. Not tried with a real injector, splicer or automation system |

## Test by hand

1. Open CAPTIONING → ANC. On the M5040G, push SEND. Make sure that the lamp comes on green and TC100 UTC runs.
2. On the M5040R, click SOURCE and pick M5040G (THIS TAP). Make sure that RECEIVE comes on and the timecode follows
   the generator's.
3. Make sure that the caption and the metadata show, and DID SDID lists 6060 ATC TIMECODE, 6101 CEA-708 CDP and
   5001 USER DATA. Make sure that the error lamps stay dark.
4. Click METADATA on the M5040G and type a new text. Make sure that the M5040R shows it within a frame.
5. Push ART. Make sure that both screens show moving ASCII art.
6. In Wireshark with the NEO dissector (payload type 100), make sure that the packets decode as ST 2110-40 with
   valid checksums.
7. On the M5040T, click row 2 and pick THIS TAP. Click row 1's line, type a line and press ENTER. Make sure that
   CHAT comes on, row 1 shows the line at once, row 2 shows it with its lamp lit, and the transcript shows it once,
   with its time.
8. Make sure that the Tap's log has one `anc-chat` line for each line (once, also when a seat hears my own line or two seats hear one talker), and that `anc-chat.jsonl` beside
   the log has the same lines.
9. On the first Tap, step SEAT to ME and read its address off ADDRESS. On a second Tap, step SEAT to SEAT 3, click
   ADDRESS and type that address (or pick the first Tap's room, its SAP name ends in CHAT, from row 3's list). Say a
   line on each Tap. Make sure that each hears the other's line once, under the other person's name and time.
10. With libmxl loaded, make sure that MXL is lit on the M5040T. Click row 3 and pick `MXL M5040T <my name>`. Say a
    line. Make sure that row 3 shows it once, and that the MXL Explorer (or the SDK's `mxl-data-probe`) lists the flow
    in `domain-wbs-anc` as `video/smpte291` with a 50 / 02 ANC element.
11. Push MXL off. Say a line. Make sure that row 3 stays quiet and the network seats still hear it.
12. On a seat, type an address with another person's sender (`/<8 hex digits>` that is not the talker's). Make sure
    that the seat stays quiet while that talker speaks; type it again without the `/…` and make sure the lines come.
13. In Wireshark (payload type 100), make sure that a chat packet's UDW starts with `01 01 04` (the format, then
    SENDER) and carries the SEQ, TIME, NAME and TEXT fields.
14. On the M5040C, pick an INPUT with speech and push CAPTION. Make sure that WHISPER shows DOWNLOAD the first time,
    then LISTENING, and that the rows come in green, some seconds late, with the time that each was said.
15. Open the loudness chart. Make sure that each row fades in at that time and moves left with the trace.

Two Taps on one computer: put each in its own network namespace (`unshare -Urnm`), joined by a `veth` pair, with no
route out and no audio server. Steps 7 to 12 then run through `/api/anc`.

Last test by hand: not recorded.

## Test this repository alone

A clone of this repository is enough: the shared crates come from git. On Linux, first install `libasound2-dev libudev-dev pkg-config`.

```sh
cargo test --locked --manifest-path rust/Cargo.toml
cargo test --locked --manifest-path rust/captions/Cargo.toml
cargo test --locked --manifest-path rust/speech/Cargo.toml
cargo test --locked --manifest-path rust/wire/Cargo.toml
```
