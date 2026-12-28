# Block diagrams: ANC.WBSps.ca

Written from `blocks.json` by `tools/block_diagrams.py`; do not edit by hand. Solid lines: audio or data. Dotted lines: side chain or control.

## M5040G ANC Generator

Read from: [rust/src/generator.rs](rust/src/generator.rs), [rust/src/art.rs](rust/src/art.rs), [rust/wire/src/st2110_40.rs](rust/wire/src/st2110_40.rs)

```mermaid
flowchart LR
    M5040G__clock(["TAI CLOCK"])
    M5040G__timecode(["TIMECODE PACKET"])
    M5040G__caption[["CAPTION TEXT"]]
    M5040G__art(["ART AND METERS"])
    M5040G__captions["CAPTION PACKETS"]
    M5040G__song(["SONG AND TEXT"])
    M5040G__meta["METADATA PACKET"]
    M5040G__send(["ST 2110-40 SEND"])
    M5040G__clock --> M5040G__timecode
    M5040G__timecode --> M5040G__send
    M5040G__captions --> M5040G__send
    M5040G__meta --> M5040G__send
    M5040G__caption -.-> M5040G__captions
    M5040G__art -.-> M5040G__captions
    M5040G__art -.-> M5040G__meta
    M5040G__song --> M5040G__meta
```

| Block | Role | What it does | Parameters |
|---|---|---|---|
| TAI CLOCK | generator | TAI (International Atomic Time) frames at 100 a second | – |
| TIMECODE PACKET | generator | ancillary timecode on line 9, every frame | – |
| CAPTION TEXT | control | the typed caption, up to 32 characters, sent again every 5 s | `anc/gen/caption` |
| ART AND METERS | generator | two rows of 16 characters of moving art, or the main left and right meters | `anc/gen/art` `anc/gen/meters` |
| CAPTION PACKETS | processor | CEA-608 pairs in a CDP (Caption Distribution Packet) on line 10, 25 a second | – |
| SONG AND TEXT | input | the typed text, else the song of the AES67 transmitters, read every 3 s | `anc/gen/text` |
| METADATA PACKET | processor | up to 255 bytes on line 11 | `anc/gen/meta` |
| ST 2110-40 SEND | output | RTP (Real-time Transport Protocol) multicast, announced by SAP (Session Announcement Protocol) | `anc/gen/enable` |

## M5040R ANC M5040R ANC Receiver

Read from: [rust/src/receiver.rs](rust/src/receiver.rs), [rust/wire/src/st2110_40.rs](rust/wire/src/st2110_40.rs)

```mermaid
flowchart LR
    M5040R_ANC__source{{"STREAM SOURCE"}}
    M5040R_ANC__receive(["ST 2110-40 RECEIVE"])
    M5040R_ANC__parse["PACKET PARSE"]
    M5040R_ANC__decode["DECODERS"]
    M5040R_ANC__readout(["READOUT"])
    M5040R_ANC__source -.-> M5040R_ANC__receive
    M5040R_ANC__receive --> M5040R_ANC__parse
    M5040R_ANC__parse --> M5040R_ANC__decode
    M5040R_ANC__decode --> M5040R_ANC__readout
    M5040R_ANC__parse --> M5040R_ANC__readout
```

| Block | Role | What it does | Parameters |
|---|---|---|---|
| STREAM SOURCE | switch | an announced smpte291 stream, or a typed group and port | `anc/rx/src` |
| ST 2110-40 RECEIVE | input | joins the multicast group on every interface; counts sequence gaps | `anc/rx/enable` |
| PACKET PARSE | processor | splits the packet into ancillary data; counts parity and checksum errors | – |
| DECODERS | processor | timecode, CEA-608 captions from the CDP, and the metadata text | – |
| READOUT | output | identifiers, lines, rates and ages in /api/anc | – |

## M5040T ANC Chat

Read from: [rust/src/chat.rs](rust/src/chat.rs), [rust/wire/src/queue.rs](rust/wire/src/queue.rs), [rust/wire/src/lib.rs](rust/wire/src/lib.rs)

```mermaid
flowchart LR
    M5040T__line(["CHAT LINE"])
    M5040T__queue["SEND QUEUE"]
    M5040T__send(["ST 2110-40 SEND"])
    M5040T__seats(["FIVE SEATS"])
    M5040T__unique>"REPEAT DROP"]
    M5040T__log[("CHAT LOG")]
    M5040T__mxl(["MXL DATA FLOWS"])
    M5040T__line --> M5040T__queue
    M5040T__queue --> M5040T__send
    M5040T__seats --> M5040T__unique
    M5040T__unique --> M5040T__log
    M5040T__line --> M5040T__log
    M5040T__queue --> M5040T__mxl
    M5040T__seats --> M5040T__mxl
```

| Block | Role | What it does | Parameters |
|---|---|---|---|
| CHAT LINE | input | the line typed under my name | `anc/chat/line` `anc/chat/name` |
| SEND QUEUE | processor | each line goes 10 times, one tick of 100 ms apart; presence each second | – |
| ST 2110-40 SEND | output | line 12, to 239.40.host.2; announced by SAP (Session Announcement Protocol) | `anc/chat/enable` |
| FIVE SEATS | input | five other talkers, each from a multicast group or an MXL (Media eXchange Layer) data flow | – |
| REPEAT DROP | detector | a line is kept once for its sender and sequence number | – |
| CHAT LOG | store | 200 lines in memory and the file anc-chat.jsonl | – |
| MXL DATA FLOWS | output | each talker's lines as an MXL data flow | `anc/chat/mxl` |

## TURRET ANC ANC receivers of the turrets and panels

Read from: [rust/src/panels.rs](rust/src/panels.rs), [rust/src/direct.rs](rust/src/direct.rs), [rust/src/receiver.rs](rust/src/receiver.rs)

```mermaid
flowchart LR
    TURRET_ANC__source{{"PANEL SOURCES"}}
    TURRET_ANC__receive(["STREAM OR MXL"])
    TURRET_ANC__address{{"ADDRESSED TO"}}
    TURRET_ANC__show["LINE SHOWN"]
    TURRET_ANC__screen(["PANEL SCREEN"])
    TURRET_ANC__reply(["REPLY"])
    TURRET_ANC__source -.-> TURRET_ANC__receive
    TURRET_ANC__receive --> TURRET_ANC__address
    TURRET_ANC__address --> TURRET_ANC__show
    TURRET_ANC__show --> TURRET_ANC__screen
    M5040T__send --> TURRET_ANC__receive
    TURRET_ANC__reply --> M5040T__queue
    M5040T__send["M5040T · ST 2110-40 SEND"]:::outside
    M5040T__queue["M5040T · SEND QUEUE"]:::outside
    classDef outside stroke-dasharray: 4 4
```

| Block | Role | What it does | Parameters |
|---|---|---|---|
| PANEL SOURCES | switch | 8 turrets and 8 panels, each its own source; this Tap's chat at start | `anc/panel/stn1/source` `anc/panel/stn2/source` `anc/panel/stn3/source` `anc/panel/stn4/source` `anc/panel/stn5/source` `anc/panel/stn6/source` `anc/panel/stn7/source` `anc/panel/stn8/source` `anc/panel/pnl1/source` `anc/panel/pnl2/source` `anc/panel/pnl3/source` `anc/panel/pnl4/source` `anc/panel/pnl5/source` `anc/panel/pnl6/source` `anc/panel/pnl7/source` `anc/panel/pnl8/source` |
| STREAM OR MXL | input | ST 2110-40 multicast or an MXL (Media eXchange Layer) data flow | – |
| ADDRESSED TO | switch | a line marked for others is dropped | – |
| LINE SHOWN | processor | the newest chat line for 300 s, else metadata, else caption, each heard within 10 s | – |
| PANEL SCREEN | output | /api/anc/panels | – |
| REPLY | output | a panel's line goes into the chat, 10 times | – |

## M5040C ANC Closed Captioner

Read from: [rust/captions/src/hear.rs](rust/captions/src/hear.rs), [rust/captions/src/speech_to_text.rs](rust/captions/src/speech_to_text.rs), [rust/captions/src/send.rs](rust/captions/src/send.rs), [rust/speech/src/cut.rs](rust/speech/src/cut.rs), [rust/wire/src/queue.rs](rust/wire/src/queue.rs)

```mermaid
flowchart LR
    M5040C__input(["INPUT FLOW"])
    M5040C__flow(["AUDIO COPY"])
    M5040C__mono(("MONO SUM"))
    M5040C__resample["TO 16 KHZ"]
    M5040C__cut>"PHRASE CUT"]
    M5040C__speech["WHISPER"]
    M5040C__rows[("CAPTION ROWS")]
    M5040C__packets["ANCILLARY PACKETS"]
    M5040C__data(["MXL DATA FLOW"])
    M5040C__send(["ST 2110-40 SEND"])
    M5040C__input --> M5040C__flow
    M5040C__input --> M5040C__mono
    M5040C__mono --> M5040C__resample
    M5040C__resample --> M5040C__cut
    M5040C__cut --> M5040C__speech
    M5040C__speech --> M5040C__rows
    M5040C__rows --> M5040C__packets
    M5040C__packets --> M5040C__send
    M5040C__packets --> M5040C__data
```

| Block | Role | What it does | Parameters |
|---|---|---|---|
| INPUT FLOW | input | an MXL (Media eXchange Layer) audio flow, default the master | `captions/src` |
| AUDIO COPY | output | the audio heard, as the flow wbs-captions-audio | – |
| MONO SUM | mixer | the average of the channels, with a peak meter | – |
| TO 16 KHZ | processor | windowed sinc | – |
| PHRASE CUT | detector | 30 ms frames; gate -50 dBFS and 9 dB over noise; ends after 0.4 s quiet; at most 5 s | – |
| WHISPER | processor | speech to text, 4 threads, joining up to 18 s when behind | `captions/enable` |
| CAPTION ROWS | store | timed rows, kept 300 s | – |
| ANCILLARY PACKETS | processor | the timed text record 5 times, and CEA-608 pairs in a CDP (Caption Distribution Packet) at 25 a second | – |
| MXL DATA FLOW | output | M5040C CAPTIONS, when the MXL library is loaded | – |
| ST 2110-40 SEND | output | to 239.40.host.3; announced by SAP (Session Announcement Protocol) | `captions/send` |

## M5041 SCTE Generator: M5041S, T, P and B

Read from: [rust/src/scte.rs](rust/src/scte.rs), [rust/wire/src/scte104.rs](rust/wire/src/scte104.rs), [web/scte.ts](web/scte.ts)

```mermaid
flowchart LR
    M5041__splice[["SPLICE KEYS"]]
    M5041__segment[["SIGNAL AND PROGRAMME"]]
    M5041__sequencer[["BREAKS AND HEARTBEAT"]]
    M5041__encode["SCTE 104 ENCODE"]
    M5041__repeat["REPEAT"]
    M5041__send(["ST 2110-40 SEND"])
    M5041__splice -.-> M5041__encode
    M5041__segment -.-> M5041__encode
    M5041__sequencer -.-> M5041__encode
    M5041__encode --> M5041__repeat
    M5041__repeat --> M5041__send
```

| Block | Role | What it does | Parameters |
|---|---|---|---|
| SPLICE KEYS | control | splice_insert: cue out, cue in, now, cancel; break length, pre-roll, auto return | – |
| SIGNAL AND PROGRAMME | control | time_signal with a segmentation descriptor; pre-roll default 4000 ms | – |
| BREAKS AND HEARTBEAT | control | default 30 s break every 120 s; splice_null each second | – |
| SCTE 104 ENCODE | processor | each order as one numbered message | – |
| REPEAT | processor | each message 3 times, 20 ms apart | – |
| ST 2110-40 SEND | output | line 13, to 239.40.host.3; empty packets every 40 ms; announced by SAP (Session Announcement Protocol) | – |

## M5041R SCTE Receiver

Read from: [rust/src/scte.rs](rust/src/scte.rs), [rust/wire/src/scte104.rs](rust/wire/src/scte104.rs), [rust/wire/src/st2110_40.rs](rust/wire/src/st2110_40.rs)

```mermaid
flowchart LR
    M5041R__receive(["ST 2110-40 RECEIVE"])
    M5041R__decode["SCTE 104 DECODE"]
    M5041R__repeats>"REPEAT DROP"]
    M5041R__judge>"JUDGE"]
    M5041R__events(["EVENT LIST"])
    M5041R__receive --> M5041R__decode
    M5041R__decode --> M5041R__repeats
    M5041R__repeats --> M5041R__judge
    M5041R__judge --> M5041R__events
```

| Block | Role | What it does | Parameters |
|---|---|---|---|
| ST 2110-40 RECEIVE | input | group and port; counts sequence gaps and other ancillary data | – |
| SCTE 104 DECODE | processor | messages with DID 41 SDID 07 | – |
| REPEAT DROP | detector | the same message number and bytes within 2 s | – |
| JUDGE | detector | ok, warn or fail: damage, pre-roll under 4 s, unmatched cues, a break 5 s overdue | – |
| EVENT LIST | output | the last 60, with counts and the open break | – |
