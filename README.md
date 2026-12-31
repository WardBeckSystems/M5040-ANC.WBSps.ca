# ANC: SMPTE ST 2110-40 ancillary data

<!-- made:blocks -->
## Block diagrams

Solid lines: audio or data. Dotted lines: side chain or control. What each block does: [BLOCKS.md](BLOCKS.md).

### M5040G ANC Generator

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

### M5040R ANC M5040R ANC Receiver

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

### M5040T ANC Chat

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

### TURRET ANC ANC receivers of the turrets and panels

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

### M5040C ANC Closed Captioner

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

### M5041 SCTE Generator: M5041S, T, P and B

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

### M5041R SCTE Receiver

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

<!-- /made:blocks -->

<!-- made:top -->
| Module | What it does | Live module | Archive document | Core code |
|---|---|---|---|---|
| **M5040G ANC Generator** | TIMECODE, CAPTIONS AND METADATA TO THE NETWORK | [#anc](https://xtm.wbsps.ca/#anc) | new module | [wbs-anc](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src) |
| **M5040R ANC Receiver** | READS TIMECODE, CAPTIONS AND METADATA | [#anc](https://xtm.wbsps.ca/#anc) | new module | [wbs-anc](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src) |
| **M5040T ANC Chat** | CHAT LINES AS ANCILLARY DATA | [#anc](https://xtm.wbsps.ca/#anc) | new module | [wbs-anc](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src) |
| **M5040C ANC Closed Captioner** | SPEECH TO TEXT, SENT AS CAPTIONS | [#anc](https://xtm.wbsps.ca/#anc) | new module | [wbs-speech](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/speech/src) |
| **M5041S SCTE Splice** | SCTE 104 CUE OUT AND CUE IN ORDERS | [#scte](https://xtm.wbsps.ca/#scte) | new module | [wbs-anc](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src) |
| **M5041T SCTE Signal** | SCTE 35 TIME SIGNAL WITH A SEGMENTATION TYPE | [#scte](https://xtm.wbsps.ca/#scte) | new module | [wbs-anc](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src) |
| **M5041P SCTE Programme** | SCTE 35 PROGRAMME, CHAPTER AND BREAK TRIGGERS | [#scte](https://xtm.wbsps.ca/#scte) | new module | [wbs-anc](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src) |
| **M5041B SCTE Breaks** | AD BREAKS ON A TIMER AND A HEARTBEAT | [#scte](https://xtm.wbsps.ca/#scte) | new module | [wbs-anc](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src) |
| **M5041R SCTE Receiver** | READS SCTE 104 TRIGGERS AND JUDGES THEM | [#scte](https://xtm.wbsps.ca/#scte) | new module | [wbs-anc](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src) |
<!-- /made:top -->

ANC.WBSps.ca holds nine Ward-Beck modules for ancillary data (ANC) over IP (Internet Protocol): SMPTE ST 2110-40,
the RFC 8331 RTP (Real-time Transport Protocol) payload of ST 291-1 ANC packets. Four are in the ANC bucket, and five
are in the [SCTE bucket](#scte-triggers-the-scte-bucket).

- The XTM shows them under **CAPTIONING → ANC** and **CAPTIONING → SCTE**.
- The Ward-Beck Audio Tap runs them (`/api/anc`, crate `wbs-anc`; the captioner `/api/captions`, crate `wbs-captions`, in a process of its own).
- The user asked for them (user, 2026-12-11: "an AnC data receiver module … and an anc data generator that generates
  a meta data payload over SMPTE ST 2110-40 payloads").

Until 2026|59 their numbers were ADG-40 (now M5040G), ADR-40 (M5040R), ADC-40 (M5040T) and ACC-40 (M5040C). The stored ids
(`adg-40`, `adr-40`, `adc-40`, `acc40`) did not change. 5040 is the network port that they use.

| Module | What it does |
|---|---|
| **M5040G** ANC generator | Sends one RTP packet for each frame (PT 100, 90 kHz, TAI clock) to `239.40.<host octet 4>.1:5040`. Discovery announces it over SAP. Each packet carries ATC timecode, CEA-608 captions in a CEA-708 CDP, and the metadata text. The Tap refuses SEND while the install profile allows no transmitter. |
| **M5040T** ANC chat room | Me and five talkers, other people (issue #1). Each line is typed; ENTER sends it at once as one ANC packet (DID 50 / SDID 02) of metadata fields (sender, sequence, time, name, text) to `239.40.<host octet 4>.2:5040`, ten times in about 1 s. Each seat is set by an ANC address or a pointer to a flow, shows that person's lines and drops the repeats. Every line goes into the Tap's log and into `anc-chat.jsonl` beside it (kept 30 days there). Discovery announces the room over SAP. The Tap refuses CHAT and a line while the install profile allows no transmitter. Each talker's lines are also written as an MXL data flow (see MXL below), and a seat can listen to an MXL data flow on this machine. |
| **M5040R** ANC receiver | Joins an ST 2110-40 stream: a stream that Discovery heard, this Tap's own M5040G, or a group and port. It shows the timecode, the captions, the metadata, and each DID/SDID with its line and count. It counts the errors: RTP sequence gaps, 10-bit parity, checksums, bad CDPs and short payloads. |
| **M5040C** ANC closed captioner | Speech to text: it listens to an MXL flow (new: the main bus) and writes what is said as closed captions, 1 to 6 s late. Each row (max. 32 characters) is ANC with the time that it was said. The XTM's loudness chart fades the rows in over its trace. See [Closed captions](#closed-captions). |

What the M5040G sends:

| Data | DID / SDID | Line | Contents |
|---|---|---|---|
| ATC timecode (ST 12-2) | 60 / 60 | 9 | Always TC100 UTC, the TCG's own LTC word (user, 2026-12-11: "this should always be the UTC 100 from the tcg"). 100 packets a second. |
| CEA-708 CDP | 61 / 01 | 10 | CEA-608 field 1 captions: the CAPTION text, roll-up 2, each 5 s. One CDP on each fourth frame (25 fps). |
| Metadata | 50 / 01 | 11 | UTF-8, max. 255 bytes. The typed METADATA; with no typed text, the song that plays ("Artist - Title" from MPRIS). |

A chat line (DID 50 / SDID 02, line 12) is ANC metadata, not plain text (owner, 2026-12-14). Its UDW is a record: the
format byte `01`, then fields, each a tag (8 bits), a length (8 bits) and the value:

| Tag | Field | Value |
|---|---|---|
| 1 | SENDER | 32 bits, big-endian: the talker's id, fixed for each Tap (made from its address), written as 8 hex digits |
| 2 | SEQ | 32 bits, big-endian: the line's number, one up for each line (it starts from the clock) |
| 3 | TIME | 64 bits, big-endian: when the line was said, UTC milliseconds since 1970 |
| 4 | NAME | UTF-8, max. 32 bytes: the talker's name |
| 5 | TEXT | UTF-8: the line |

SENDER and SEQ must be there; a reader skips a tag it does not know. The whole UDW is max. 255 bytes: the text is cut
on a character to what is left (194 bytes with a name of 32). A record without TEXT is a presence packet: the room
sends one each second, so each seat shows the talker's name before the first line. A seat drops repeats by SENDER and
SEQ, and the transcript stamps each line with its TIME (shown as TC100 UTC).

A seat's address: `<group>[:<port>]` (an ANC address, port 5040 when left out), `mxl:<flow id>` (a pointer to an MXL
data flow on this machine), `@own` / `THIS TAP` (this Tap's own room), `NONE`, or the Discovery key of an ST 2110-40
stream. `/<sender>` after it (1 to 8 hex digits) keeps only that person's lines. My own address is
`<my group>:5040/<my sender>` (`chat.addr`); it is the one to give the other people.

## Manual

<!-- made:manual -->
The same manual is in the console: put the pointer on the module and press **?**.

- M5040G ANC Generator
- M5040R ANC Receiver
- M5040T ANC Chat
- M5040C ANC Closed Captioner
- M5041S SCTE Splice
- M5041T SCTE Signal
- M5041P SCTE Programme
- M5041B SCTE Breaks
- M5041R SCTE Receiver

### M5040G ANC Generator

#### What it is for

The M5040G sends ancillary data: small packets of text and time that travel beside the picture. Use it to give a receiver timecode, captions or metadata, or to test a receiver.

#### How it works

The Audio Tap makes one packet for each frame and sends it over the network as SMPTE ST 2110-40. It announces the stream over SAP (Session Announcement Protocol), so receivers can find it. TC, CC and META select what goes into the stream. METERS and ART put moving text in the place of the caption and the metadata.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **Send lamp** | Lights while the module sends. |
| 2 | **SEND** | Starts or stops the stream. It starts off. |
| 3 | **TC** | Puts the timecode into the stream. It starts on. |
| 4 | **CC** | Puts the caption into the stream, as CEA-608 captions. It starts on. |
| 5 | **META** | Puts the metadata into the stream. It starts on. |
| 6 | **METERS** | Sends the left and right main meters as text, from −42 to 0 dBFS, in the place of the caption and the metadata. |
| 7 | **ART** | Sends moving figures made of letters in the place of the caption and the metadata. |
| 8 | **TC100 UTC** | Shows the timecode that goes out, in UTC (Coordinated Universal Time). |
| 9 | **CAPTION** | Shows the caption that goes out. Click it to type up to 32 characters. The Enter key keeps the text, and the Escape key does not. |
| 10 | **METADATA** | Shows the metadata that goes out. Click it to type up to 255 characters. When it is empty, the name of the song that plays goes out. |

#### How to send a caption to a receiver

1. Make sure that CC is lit.
2. Click CAPTION, type the text and push the Enter key.
3. Push SEND until it lights.
4. Select this stream on the receiver, such as the M5040R beside it.

**Result:** The caption shows on the receiver.

#### How to send the name of the song

1. Make sure that META is lit.
2. Click METADATA, delete the text and push the Enter key.
3. Push SEND until it lights.
4. Play music that has a title.

**Result:** METADATA shows the title, and the receiver gets it.

#### How to test a receiver with moving data

1. Push METERS and SEND until both light.
2. Play sound in the console.
3. Look at the text on the receiver.

**Result:** The text on the receiver moves with the sound.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The receiver gets no caption. | METERS or ART has the place of the caption. | Push METERS or ART so that its light goes out. |
| The Send lamp lights, but the receiver finds nothing. | The receiver is on a different network, or the switch does not pass multicast. | Select the stream on the M5040R of this computer first, then check the network. |
| The screens show NO TAP. | The Audio Tap does not run on this computer. | Start the Ward-Beck Audio Tap. |

### M5040R ANC Receiver

#### What it is for

The M5040R reads the ancillary data of one stream. Use it to see the timecode, the caption and the metadata that a sender gives, and to check that the data is not damaged.

#### How it works

The Audio Tap joins the stream that you pick, and takes each ST 2110-40 packet apart. The screens show the newest values. The list shows each type of data by its two numbers, DID and SDID. The Tap also counts lost packets and damaged data.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **SOURCE** | Selects the stream. The list has the M5040G of this Tap and each stream that is found on the network. A pick also turns RECEIVE on. |
| 2 | **Receive lamp** | Green while packets come. Red when there are errors. |
| 3 | **RECEIVE** | Joins or leaves the stream. |
| 4 | **TIMECODE** | Shows the timecode of the stream. |
| 5 | **CAPTION** | Shows the caption of the stream. |
| 6 | **METADATA** | Shows the metadata of the stream. |
| 7 | **DID SDID list** | Shows the numbers of each type of data in the stream. |
| 8 | **ERRORS** | Counts lost packets (SEQ), damaged words (PAR) and wrong sums (SUM). Click it to set all counts to zero. |

#### How to read the data of a stream

1. Click SOURCE and pick the stream.
2. Look at the Receive lamp.
3. Read TIMECODE, CAPTION and METADATA.

**Result:** The lamp is green and the timecode runs.

#### How to check a connection for errors

1. Pick the stream at SOURCE.
2. Click ERRORS to set the counts to zero.
3. Wait for some minutes.
4. Read ERRORS again.

**Result:** All three counts stay at zero on a good connection.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The Receive lamp stays dark. | No packets come: the sender is off, or the network does not pass the multicast. | Turn the sender on. Try the M5040G (THIS TAP) to check this computer. |
| SEQ goes up. | Packets get lost on the network. | Check the switch and the cable, and do not use Wi-Fi for this stream. |
| CAPTION stays empty, but the timecode runs. | The sender does not send captions. | Read the DID SDID list: 61 / 01 is the type for captions. |
| The screens show NO TAP. | The Audio Tap does not run on this computer. | Start the Ward-Beck Audio Tap. |

### M5040T ANC Chat

#### What it is for

The M5040T lets up to six people write short lines to each other through ancillary data. Use it between two sites that have a media network, but no other way to talk.

#### How it works

The room has six seats. The first is you, and the other five listen to the other people. CHAT sends your name and your lines as ST 2110-40. Each person gives the others their ADDRESS, and types the addresses of the others into the seats. With MXL (Media eXchange Layer) lit, the room also works through shared memory. All people on the network can read the lines.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **CHAT** | Enters or leaves the room. The lamp above it lights while you are in the room. |
| 2 | **MXL** | Also uses MXL flows. It stays dark when this Tap has no MXL library. |
| 3 | **SEAT** | Selects the seat that ADDRESS shows: ME, or SEAT 2 to SEAT 6. |
| 4 | **ADDRESS** | Shows the address of the selected seat. At ME it is your own address, which you give to the others. The usual port is 5040. |
| 5 | **My name** | The first row of ROOM. Click it to type your name. |
| 6 | **My line** | The place where you write. Click it, type up to 40 characters and push the Enter key to say the line. It also turns CHAT on. |
| 7 | **Seats 2 to 6** | One row for each other person. Click a row to pick a stream or to type an address. Its lamp lights for 5 s after a new line. |
| 8 | **Seat names** | The labels of the other people. Click one to type a name. |
| 9 | **TRANSCRIPT** | Shows the last 12 lines. Your lines are green, and the others are red. |

#### How to talk to a person at another site

1. Click My name and type your name.
2. Step SEAT to ME and read ADDRESS.
3. Tell the other person this address, and ask for theirs.
4. Click the row of seat 2 and select TYPE AN ADDRESS.
5. Type the address of the other person.
6. Click My line, type a line and push the Enter key.

**Result:** Your line shows in green in TRANSCRIPT, and the answer shows in red.

#### How to see who speaks

1. Click each of the Seat names and type who sits there.
2. Watch the lamps of the seats.

**Result:** The lamp of a seat lights for 5 s when that person writes a line.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The other person does not see your lines. | Your address is not in a seat of the other person, or CHAT is off. | Push CHAT until it lights, and read ADDRESS to the other person again. |
| MXL stays dark. | This Tap has no MXL library. | Work without it: the room uses the network. |
| A stranger can read the lines. | The lines are open data on the network. | Do not write secrets in this room. |
| The screens show NO TAP. | The Audio Tap does not run on this computer. | Start the Ward-Beck Audio Tap. |

### M5040C ANC Closed Captioner

#### What it is for

The M5040C writes captions of the programme, from the speech in one flow. Use it to put captions on a programme that has none, or to have a text of what was said.

#### How it works

The Audio Tap listens to INPUT and changes the speech to text with a Whisper model on this computer. No sound leaves the computer. SEND gives the captions to the network as ST 2110-40. The captions also show on the chart of the M437. A line in green has come back as ancillary data, so it was really sent.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **INPUT** | Selects the flow with the speech. Without a pick, CAPTION uses the main bus. |
| 2 | **INPUT lamp** | Lights when the input is above −50 dBFS. |
| 3 | **WHISPER** | Shows the state: OFF, DOWNLOAD with a %, LOADING, LISTENING, WRITING, PICK AN INPUT or ERROR. |
| 4 | **MODEL** | Selects the model: tiny, base or small. The list gives the size in MB. A larger model hears better and works harder. |
| 5 | **LANGUAGE** | Selects the language that is spoken. |
| 6 | **CAPTION** | Starts or stops the captions. It starts off. |
| 7 | **SEND** | Sends the captions to the network as ST 2110-40. |
| 8 | **CAPTIONS UTC** | Shows the captions of the last five minutes with their times. |
| 9 | **CLEAR** | Takes the captions away, here and on the chart. |

#### How to write captions of a programme

1. Click INPUT and pick the flow with the speech.
2. Click LANGUAGE and pick the spoken language.
3. Push CAPTION until it lights.
4. Wait until WHISPER shows LISTENING.
5. Read CAPTIONS UTC.

**Result:** Each phrase comes as a line with its time.

#### How to send the captions to a receiver

1. Push SEND until it lights.
2. Select this stream at SOURCE of the M5040R.
3. Look for green lines in CAPTIONS UTC.

**Result:** Green lines have gone out and come back as ancillary data.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| WHISPER stays at DOWNLOAD. | The model comes from the internet the first time. | Wait, or pick a smaller model at MODEL. |
| The captions are wrong when music plays. | The model hears the music and the speech together. | Pick a flow at INPUT that has only the microphone. |
| The captions come late. | The computer is too slow for this model. | Pick a smaller model at MODEL. |
| The screens show NO TAP. | The Audio Tap does not run on this computer. | Start the Ward-Beck Audio Tap. |

### M5041S SCTE Splice

#### What it is for

The M5041S tells a splicer when to leave the programme and when to come back. Use it to start and end a commercial break by hand.

#### How it works

Each key makes a splice\_insert message of SCTE 104, the standard language between an automation system and a splicer. Each message goes out three times over ST 2110-40, 20 ms apart. The PRE-ROLL gives the splicer time to prepare: the splice happens that many seconds after the push. BREAK is the length that the message gives. With AUTO RETURN on, the splicer comes back by itself after that time.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **Send lamp** | Green while the generator can send. It lights with your first message. Red for a fault. |
| 2 | **EVENT** | Shows the number of the last cue out. |
| 3 | **CUE OUT** | Leaves the programme after the PRE-ROLL, for the length of BREAK. |
| 4 | **CUE OUT NOW** | Leaves the programme at once. |
| 5 | **CUE IN** | Comes back to the programme after the PRE-ROLL. |
| 6 | **CUE IN NOW** | Comes back to the programme at once. |
| 7 | **CANCEL** | Cancels the last cue out, before it happens. |
| 8 | **BREAK** | Sets the length of the break: 15 s, 30 s, 1:00, 1:30, 2:00, 3:00 or 5:00. It starts at 30 s. |
| 9 | **PRE-ROLL** | Sets the time before the splice: NONE, 2, 4, 5 or 8 s. It starts at 4 s. The M5041T and the M5041P use it too. |
| 10 | **AUTO RETURN** | ON: the splicer comes back by itself after BREAK. OFF: you must push CUE IN. It starts at ON. |

#### How to start a break with an automatic return

1. Turn BREAK to the length of the break.
2. Turn PRE-ROLL to 4 S.
3. Make sure that AUTO RETURN is ON.
4. Push CUE OUT 4 seconds before the break must start.

**Result:** The splicer leaves the programme after 4 s and comes back at the end of the break.

#### How to end a live break by hand

1. Turn AUTO RETURN to OFF.
2. Push CUE OUT before the break.
3. Push CUE IN 4 seconds before the programme must come back.

**Result:** The splicer stays in the break until your CUE IN.

#### How to stop a break that was a mistake

1. Push CANCEL before the PRE-ROLL is over.
2. Push CUE IN NOW when the break has already started.

**Result:** The programme stays, or comes back at once.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The splicer does not react. | It does not listen to this stream. | Open the M5041R on the second tab, turn RECEIVE to ON and look for the message. |
| The break starts too late. | PRE-ROLL moves the splice after the push. | Push CUE OUT earlier, or use CUE OUT NOW. |
| The programme does not come back. | AUTO RETURN is OFF. | Push CUE IN, or CUE IN NOW. |
| Nothing happens at a push. | The Audio Tap does not run. | Start the Ward-Beck Audio Tap. |

### M5041T SCTE Signal

#### What it is for

The M5041T marks where advertisements start and end, and who may put them in. Use it when the system behind you replaces advertisements from these marks.

#### How it works

Each key makes a time\_signal message with one segmentation type. The PROVIDER keys are for the advertisements of the network, and the DISTRIBUTOR keys for those of the local station. A type key sends at once and stays lit. Each message goes out three times over ST 2110-40, 20 ms apart. The PRE-ROLL of the M5041S sets how long before the moment the message comes.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **SEND** | Sends the lit type again. |
| 2 | **CANCEL** | Cancels the event of the lit type. |
| 3 | **PROVIDER AD START** | The red mushroom key. Marks the start of an advertisement of the network. It is the lit type at the start. |
| 4 | **PROVIDER keys** | AD END, PLACEMENT START, PLACEMENT END, PROMO START and PROMO END of the network. A placement is a place that can hold several advertisements. |
| 5 | **DISTRIBUTOR keys** | AD START, AD END, PLACEMENT START and PLACEMENT END of the local station. |
| 6 | **LENGTH** | Sets the length that the message gives, from 15 s to 60:00, or NOT TOLD. It starts at 30 s. The M5041P uses it too. |

#### How to mark one advertisement of the network

1. Turn LENGTH to the length of the advertisement.
2. Push PROVIDER AD START, one PRE-ROLL before it starts.
3. Push AD END of the PROVIDER keys, one PRE-ROLL before it ends.

**Result:** The system behind you knows the start, the end and the length.

#### How to give a local station room for its advertisements

1. Turn LENGTH to the length of the room.
2. Push PLACEMENT START of the DISTRIBUTOR keys.
3. Push PLACEMENT END of the DISTRIBUTOR keys when the room ends.

**Result:** The local station can fill the time between the two marks.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The advertisement is not replaced. | The receiver expects a different type. | Ask which type it uses. Then push that key, PROVIDER or DISTRIBUTOR. |
| A push sent the wrong type. | A type key sends at once. | Push CANCEL while that key is lit. |
| The receiver says that there is no length. | LENGTH is at NOT TOLD. | Turn LENGTH to the correct time, then push SEND. |

### M5041P SCTE Programme

#### What it is for

The M5041P marks the programme itself: its start and end, its chapters and its breaks. Use it so that a recorder or a replay service knows where each programme begins.

#### How it works

Each key makes a time\_signal message with one segmentation type, sends it at once and stays lit. Each message goes out three times over ST 2110-40, 20 ms apart. The UPID (Unique Program Identifier) names the programme in the message. LENGTH is on the M5041T, and PRE-ROLL is on the M5041S: both also count here.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **SEND** | Sends the lit type again. |
| 2 | **CANCEL** | Cancels the event of the lit type. |
| 3 | **PROGRAM keys** | START, END, EARLY TERMINATION (it ends before its time) and RESUMPTION (it goes on after a stop). |
| 4 | **CHAPTER keys** | START and END of a part of the programme. |
| 5 | **BREAK keys** | START and END of a break in the programme. |
| 6 | **UNSCHEDULED keys** | START and END of an event that was not planned, such as news. |
| 7 | **IDENTIFICATION** | Names the content that plays now, with its UPID. |
| 8 | **UPID** | Takes the identity of the programme, up to 60 characters. It can stay empty. |

#### How to mark the start and the end of a programme

1. Click UPID and type the identity of the programme.
2. Push START of the PROGRAM keys when the programme begins.
3. Push END of the PROGRAM keys when it ends.

**Result:** The receiver knows the identity, the start and the end of the programme.

#### How to mark news that breaks into a programme

1. Push START of the UNSCHEDULED keys when the news begins.
2. Push END of the UNSCHEDULED keys when it is over.
3. Push RESUMPTION of the PROGRAM keys when the programme goes on.

**Result:** The replay service can leave the news out of the programme.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The receiver puts two programmes together. | The first programme has no END. | Push END, then push START for the next programme. |
| The receiver shows an old identity. | UPID still has the text of the last programme. | Type the new UPID before you push START. |
| The mark comes too late. | The PRE-ROLL of the M5041S is added to your push. | Turn PRE-ROLL to NONE, or push earlier. |

### M5041B SCTE Breaks

#### What it is for

The M5041B makes breaks by itself, again and again. Use it to test a splicer for hours without a person at the keys.

#### How it works

With SEQUENCE on, the Audio Tap sends a cue out, waits for the length of BREAK and sends a cue in. It starts again each EVERY seconds. HEARTBEAT sends an empty message each second, so that the splicer knows that the connection lives. The sequence runs in the Tap, also when you close the page.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **Sequence lamp** | Green while SEQUENCE is on. Red while a break runs. |
| 2 | **State screen** | Shows OFF, NEXT IN with the seconds, IN BREAK with the seconds, or NO TAP. |
| 3 | **SEQUENCE** | Starts or stops the breaks. It starts at OFF. |
| 4 | **HEARTBEAT** | Sends an empty message each second. It starts at OFF. |
| 5 | **BREAK** | Sets the length of each break, from 10 s to 3:00. It starts at 30 s. |
| 6 | **EVERY** | Sets the time from one break to the next, from 30 s to 30:00. It starts at 2:00. |
| 7 | **SENT** | Shows the last five messages. |
| 8 | **CONNECT** | In INJECTOR. Opens or closes the connection to the injector. It never opens by itself, and it does not come back after a fault. |
| 9 | **ADDRESS:PORT** | In INJECTOR. Shows the address of the injector or splicer. Set it through the API of the Audio Tap. The Tap keeps it. |
| 10 | **Injector line** | In INJECTOR. Shows OFF, OPENING or OPEN, and how many orders the injector accepted, refused or did not answer. |

#### How to test a splicer for a long time

1. Turn BREAK to 15 S.
2. Turn EVERY to 1:00.
3. Turn HEARTBEAT to ON.
4. Turn SEQUENCE to ON.
5. Look at the splicer and at SENT.

**Result:** The splicer goes into a break each minute and comes back after 15 s.

#### How to check that the connection lives

1. Turn SEQUENCE to OFF.
2. Turn HEARTBEAT to ON.
3. Look at the count of messages on the splicer.

**Result:** The splicer counts one message each second, and the programme does not change.

#### How to send the orders to an injector too

1. Read ADDRESS:PORT in INJECTOR. Make sure that it is the address of the injector.
2. Turn CONNECT to ON.
3. Wait for OPEN on the Injector line.
4. Push CUE OUT on the M5041S.

**Result:** The Injector line counts one more OK when the injector accepts the order.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| Breaks happen in a programme that is on the air. | SEQUENCE is on. It also runs without a page. | Turn SEQUENCE to OFF, then push CUE IN NOW on the M5041S. |
| The breaks follow without programme between them. | EVERY is not longer than BREAK. | Turn EVERY up, or turn BREAK down. |
| The State screen shows NO TAP. | The Audio Tap does not run on this computer. | Start the Ward-Beck Audio Tap. |

### M5041R SCTE Receiver

#### What it is for

The M5041R listens to SCTE 104 messages and judges each one. Use it to find out why a splicer did not react, or to check an automation system before a show.

#### How it works

The Audio Tap joins the stream at GROUP:PORT. The start is the generator of this same Tap. It reads each message and says OK, WARN or FAIL. WARN is a message that can work but is not good practice, such as a PRE-ROLL below 4 s. FAIL is damaged data. A repeat of a message is counted, but not judged again.

#### On the face

| No. | Control | What it does |
|---|---|---|
| 1 | **Receive lamp** | Green while packets come. Red for a fault. |
| 2 | **RECEIVE** | Joins or leaves the stream. It starts at OFF. |
| 3 | **GROUP:PORT** | Takes the address of the stream. When you type an address, RECEIVE goes to ON. |
| 4 | **CLEAR** | Empties the list and sets the counts to zero. |
| 5 | **Counts** | Show MESSAGES, REPEATS, OK, WARN, FAIL and GAPS. GAPS are lost packets. |
| 6 | **Break clock** | Shows IN PROGRAMME, or IN BREAK with the number of the event and its time. |
| 7 | **Judged list** | Shows the last 12 messages with the result and the reason. |
| 8 | **LISTEN** | In TCP. Waits for automation systems that send SCTE 104 over TCP, and judges their orders. It is OFF after each start. |
| 9 | **INTERFACE:PORT** | In TCP. Shows where the listener waits. 127.0.0.1 is this computer only. Set it through the API of the Audio Tap. |
| 10 | **Listener line** | In TCP. Shows how many automation systems are connected, and the messages with OK, WARN and FAIL. |

#### How to check your own cue keys

1. Leave GROUP:PORT at its start value.
2. Turn RECEIVE to ON.
3. Go to the first tab and push CUE OUT on the M5041S.
4. Come back and read the Judged list.

**Result:** The list shows the cue out with OK, and the Break clock shows IN BREAK.

#### How to check an automation system

1. Click GROUP:PORT and type the address of the stream.
2. Push CLEAR.
3. Ask the operator to run one break.
4. Read WARN and FAIL in the Counts, and the reasons in the Judged list.

**Result:** Each message has a result, and a WARN or a FAIL tells you what to correct.

#### How to check an automation system over TCP

1. Read INTERFACE:PORT in TCP. Make sure that the automation system can reach that address.
2. Turn LISTEN to ON.
3. Ask the operator to connect and to run one break.
4. Read the Listener line.

**Result:** The line shows 1 OF 4 CONNECTED, and each order has OK, WARN or FAIL.

#### If something is wrong

| What you see or hear | Why | What to do |
|---|---|---|
| The Receive lamp stays dark. | No packets come from this address. | Check GROUP:PORT, and make sure that the sender runs. |
| The list warns that the pre-roll is short. | The message came less than 4 s before the splice. | Set the PRE-ROLL of the sender to 4 s or more. |
| The list warns about a cue in without a cue out. | The receiver started in the middle of a break. | Push CLEAR and wait for the next break. |
| FAIL goes up. | The data has damage: wrong parity, sum or size. | Look at GAPS. Check the network, then the sender. |
<!-- /made:manual -->

## Front

<!-- made:front -->
<img src="docs/front.png" alt="The front of the M5040G ANC Generator" height="420">
<img src="docs/front-m5040r.png" alt="The front of the M5040R ANC Receiver" height="420">
<img src="docs/front-m5040t.png" alt="The front of the M5040T ANC Chat" height="420">
<img src="docs/front-m5040c.png" alt="The front of the M5040C ANC Closed Captioner" height="420">
<!-- /made:front -->

## In its bucket

<!-- made:bucket -->
<img src="docs/bucket.png" alt="The whole bucket: ANC in the XTM" width="100%">
<!-- /made:bucket -->

## Its board

<!-- made:board -->
Hold the model number M5040G for 0.6 s: the board opens.

<img src="docs/pcb.png" alt="The board: IN, GUIDE, CIRCUIT, SETTINGS, OUT" width="100%">
<!-- /made:board -->

## How to use

<!-- made:use -->
Open the XTM at [#anc](https://xtm.wbsps.ca/#anc) and [#scte](https://xtm.wbsps.ca/#scte). The [Ward-Beck Audio Tap](https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap) must run on the same computer.

The steps of each job are in the [Manual](#manual).
<!-- /made:use -->

In the XTM, open MOIP → ANC. To see data go round with no other equipment, push SEND on the M5040G, then pick M5040G
(THIS TAP) at SOURCE on the M5040R. SEND and CHAT go out on the network.

## Controls

M5040G (the generator):

| Control | What it does |
|---|---|
| SEND | Turns the generator on and off. The lamp is green while it sends and red on an error. |
| TC, CC, META | Turn the timecode, the captions and the metadata on and off. |
| ART | Puts random moving ASCII art (`rust/src/art.rs`, 10 pieces) in place of the caption and the metadata. A new piece plays each 12 s (user, 2026-12-12: "a bunch of randome moving asci art as well"). |
| TC100 UTC | The timecode that goes out. Green while it sends. |
| CAPTION | The caption (max. 32 characters). Click it to type into a box (user, 2026-12-12: "in the caption and meta data I would like to be able to type into a box"). ENTER or a click elsewhere keeps the text. Escape keeps the old text. |
| METADATA | The metadata (max. 255 characters). Click it to type. An empty METADATA sends the song that plays. |

M5040R (the receiver):

| Control | What it does |
|---|---|
| SOURCE | The stream that it takes. Click it to see the list: M5040G (THIS TAP) and each ST 2110-40 stream that Discovery heard. A pick turns RECEIVE on. |
| RECEIVE | Joins the stream and lets it go. The lamp is green while packets come and red on errors. |
| TIMECODE, CAPTION, METADATA | What came. |
| DID SDID | Each DID / SDID that came, with its name. Its lamp is lit while it comes. |
| ERRORS (SEQ, PAR, SUM) | Sequence gaps, parity errors, and checksum errors with bad CDPs and short payloads. Click to set the counts to zero. |

M5040T (the chat room):

| Control | What it does |
|---|---|
| CHAT | Joins and leaves the room: my presence goes out and the five seats listen. Saying a line turns it on. The lamp is green in the room, red on an error or a refusal. |
| MXL | Writes each talker's lines as an MXL data flow (on by default). The lamp is green while the room writes, red on an MXL error. Without libmxl the key is dark and cannot be pressed: the room works over the network alone. |
| SEAT | A setting ring: ME, then SEAT 2 … 6. BACK and NEXT step round it; a click on its screen gives the list. It picks the row that ADDRESS shows; a click on a row picks it too, and the picked row glows. |
| ADDRESS | The picked seat's address on a red screen: the place (`239.40.7.2:5040`, `MXL:<flow id>`, THIS TAP or NONE) and, on the second row, the person it keeps (`/<sender>`, else ANY TALKER). Click it to type an address on the dot keyboard; ENTER sets the seat, and an empty address or NONE empties it. On ME it shows my own address in green, to give the other people. |
| Row 1 (me) | My name on yellow and my last line. Click the line to type a new one on the dot keyboard; ENTER sends it at once. Click the name to rename me. |
| Rows 2-6 (the talkers) | Each talker's name on yellow (the seat's label, else the name the talker sends), a lamp lit for 5 s after a line, and the last line. Click the name to type the seat's label. Click the row for the list: NONE, TYPE AN ADDRESS, THIS TAP (a test on one box), an ST 2110-40 stream that Discovery heard, or an MXL data flow on this machine (MXL …). |
| TRANSCRIPT | The last lines, oldest first: each line's time (the sender's TIME as TC100 UTC, to the second), who and what; mine green, the talkers' red. The hover gives the whole timecode, the sender id and the line number. |

Without the Tap, each module shows **NO TAP**.

## Ins and outs

<!-- made:io -->
| Module |  | Flow | Channels | Rate |
|---|---|---|---|---|
| M5040G | in | `TC100 UTC` | – | – |
| M5040C | in | `wbs-flow-master-stereo` | – | – |
| M5040C | out | `wbs-captions-audio` | – | – |

Control by a protocol: each line of [Parameters](#parameters) has the same path in NMOS IS-12, NMOS IS-07 (a tally), Ember+ and SMPTE ST 2138. By RPC, `anc/gen/enable` is `GetAncGenEnable` and `SetAncGenEnable`; by OSC, the address `/anc/gen/enable`.
<!-- /made:io -->

## API

<!-- made:api -->
The Tap answers on `http://localhost:8467`. The answers below are from a Tap with no settings, cut where "…" stands. Send a body with `curl -s localhost:8467/<route> -d '<body>'`.

**`GET /api/anc/panels?panel=stn1`**

```json
{
  "addr": "@own",
  "src": "@own",
  "src_name": "THIS TAP",
  "group": "127.0.0.1",
  "port": 5040,
  "kind": "",
  "from": "",
  "text": "",
  "error": "",
  "live": false,
  "id": "stn1",
  "sender": "15CDF083",
  "lines": [],
  "people": [],
  "…": "1 more key"
}
```

**`GET /api/anc`**

```json
{
  "gen": {
    "enable": false,
    "name": "WBS-TAP ANC",
    "caption": "WARD-BECK SYSTEMS ANC TEST",
    "song": "",
    "text": "",
    "art": false,
    "meters": false,
    "art_names": "",
    "…": "14 more keys"
  },
  "rx": {
    "enable": false,
    "src": "",
    "src_name": "",
    "group": "239.40.20.1",
    "port": 5040,
    "packets": 0,
    "anc": 0,
    "pps": 0,
    "…": "15 more keys"
  },
  "chat": {
    "enable": false,
    "name": "WBS-TAP",
    "line": "",
    "group": "239.40.20.2",
    "port": 5040,
    "addr": "239.40.20.2:5040/66B3E51E",
    "sender": "66B3E51E",
    "dest": "127.0.0.1:5040",
    "…": "14 more keys"
  },
  "sources": []
}
```

**`POST /api/anc`**. The answer is the new state, as `GET` gives it.

```jsonc
{"gen":{"enable":true}}
{"gen":{"enable":false}}
```

**`GET /api/captions`**

```json
{
  "id": "ACC-40",
  "now_ms": 1797520981115,
  "enable": false,
  "send": false,
  "src": "wbs-flow-master-stereo",
  "src_label": "",
  "channels": 0,
  "rate": 0,
  "dbfs": -120,
  "state": "off",
  "progress": 0,
  "size": "base",
  "models": [{ "size": "tiny", "mb": 151, "here": false }, "… 2 more"],
  "lang": "en",
  "…": "11 more keys"
}
```

**`POST /api/captions`**. The answer is the new state, as `GET` gives it.

```jsonc
{"enable":false}
{"send":false}
```
<!-- /made:api -->

```
GET  /api/anc   {gen: {...}, rx: {...}, sources: [{key, name, protocol}]}
POST /api/anc   {"gen": {"enable": true, "tc": true, "cc": true, "meta": true, "art": false, "text": "...", "caption": "...", "name": "...", "group": "239.40.1.1", "port": 5040}}
POST /api/anc   {"rx": {"enable": true, "src": "<Discovery key>"}}  or  {"rx": {"group": "239.40.1.1", "port": 5040}}  or  {"rx": {"clear": true}}
POST /api/anc   {"chat": {"enable": true, "name": "DIRECTOR", "line": "STAND BY", "clear": false, "mxl": true,
                          "seats": [{"addr": "239.40.7.2:5040/1A2B3C4D", "name": "PRODUCER"}, {"addr": "mxl:<flow id>"}, {"src": "<Discovery key>"}, {"src": "@own"}, {"addr": "NONE"}]}}
```

`GET` fields:

| Field | Contents |
|---|---|
| `gen` | `enable`, `name`, `caption`, `song`, `text`, `art`, `art_names`, `cap_now`, `meta_now`, `rate`, `tc`, `cc`, `meta`, `group`, `port`, `frames`, `timecode`, `error`, `dest`, `up_s`, `refused` |
| `rx` | `enable`, `src`, `src_name`, `group`, `port`, `packets`, `anc`, `pps`, `seq_gaps`, `parity_errors`, `checksum_errors`, `truncated`, `not_anc`, `cdp_bad`, `from`, `pt`, `fps`, `age_s` (−1: nothing yet), `timecode`, `caption`, `text`, `error`, `dids[]` (`did`, `sdid`, `name`, `count`, `line`, `age_s`) |
| `chat` | `enable`, `name`, `line` (my last line), `addr` (my address), `sender` (my sender id), `group`, `port`, `dest`, `sent`, `error`, `rate`, `refused`, `mxl` (the setting), `mxl_on` (it writes: the setting and libmxl loaded), `mxl_loaded`, `mxl_flow` (my flow id), `mxl_grains`, `mxl_error`, `mxl_sources[]` (the MXL data flows on this machine: `key` = `mxl:<flow id>`, `name`, `protocol` MXL), `transcript` (the path of `anc-chat.jsonl`), `seats[]` (`src`, `src_name`, `name`, `talker`, `shown`, `group`, `port`, `packets`, `lines`, `age_s`, `line_age_s`, `last_line`, `error`, `kind` = `""` / `net` / `mxl`, `mxl_flow`, `addr`, `sender` (the person it keeps, `""` = anyone), `heard_sender`), `lines[]` (the last 50, oldest first: `at` and `tc` (the line's TIME), `heard`, `seat` 0 = me, `sender`, `name`, `text`, `seq`) |
| `sources` | Each ST 2110-40 stream that Discovery heard: `key`, `name`, `protocol` |

`POST` limits: `name` max. 64 characters, `caption` max. 32, `text` max. 255, `group` an IPv4 address, `port` 1 … 65535.
`POST {"gen": {"enable": true}}`, `{"chat": {"enable": true}}` and `{"chat": {"line": "…"}}` answer 409 `{refused}`
while the install profile allows no transmitter. In `chat`: `name` max. 32 bytes; `seats` up to 5, `null` leaves a
seat; `addr` is an address as above; `src` is a Discovery key, `@own` (this Tap's room), `mxl:<flow id>` (an MXL data
flow) or `""` (an empty seat); `sender` (8 hex digits, `""` = anyone) sets the person a seat keeps.

Each line is logged once, in the Tap's log (`anc-chat`, `<TC100> NAME: text`, the TC100 of the line's TIME) and in
`anc-chat.jsonl` beside the log (one JSON object a line). A line is kept 30 days (owner, 2026-12-25): when the Tap
starts, and once a day after, older lines are removed from the file and from memory (my last line, each seat row, the panels' histories and the M5040R's log too), so a line stays at most about a day
past its 30. A line is dated by when it was heard here; a row that cannot be dated is kept. A removal never follows a
clock that jumped: when the clock reads earlier than the last removal, more than a day and an hour after it, or no
removal is known (a first start), no line is removed until the clock has run evenly for one hour. The time of the last
removal is kept in `anc-chat.clock` beside the transcript. The 30 days are for the transcript: the Tap's log (`tap.log`,
`tap.log.1`) keeps its own rotation and is not pruned by this. Within the 30 days the Tap keeps the last 200 lines in memory, the API gives the last 50 and the face shows the
last 12.

The Tap keeps the settings in `anc.json` beside its log (the room: CHAT, MXL, my name and the seats). The parameters
`anc/gen/enable`, `anc/gen/meta`, `anc/gen/caption`, `anc/gen/text`, `anc/gen/art`, `anc/rx/enable`, `anc/rx/src`,
`anc/chat/enable`, `anc/chat/name`, `anc/chat/line` and `anc/chat/mxl` give the same settings to IS-07, IS-12, the
API card and LOGIC.

## Parameters

<!-- made:params -->
| Path | Label | Kind | Range | Unit | Step |  |
|---|---|---|---|---|---|---|
| `anc/gen/enable` | M5040G · SEND | bool | true, false | – | – | get, set |
| `anc/gen/meta` | M5040G · META | bool | true, false | – | – | get, set |
| `anc/gen/caption` | M5040G · CAPTION | text | – | – | – | get, set |
| `anc/gen/text` | M5040G · METADATA (typed; empty = the song) | text | – | – | – | get, set |
| `anc/gen/art` | M5040G · ART (moving ASCII art) | bool | true, false | – | – | get, set |
| `anc/gen/meters` | M5040G · METERS (the main meters' L and R) | bool | true, false | – | – | get, set |
| `anc/rx/enable` | M5040R · RECEIVE | bool | true, false | – | – | get, set |
| `anc/rx/src` | M5040R · SOURCE | text | – | – | – | get, set |
| `anc/chat/enable` | M5040T · CHAT ON | bool | true, false | – | – | get, set |
| `anc/chat/name` | M5040T · MY NAME | text | – | – | – | get, set |
| `anc/chat/line` | M5040T · SAY (a chat line) | text | – | – | – | get, set |
| `anc/chat/mxl` | M5040T · MXL (each talker's lines as an MXL data flow) | bool | true, false | – | – | get, set |
| `anc/panel/stn<n>/source`, n = 1 … 8 | TURRET 1 · ANC RECEIVER | text | – | – | – | get, set |
| `anc/panel/pnl<n>/source`, n = 1 … 8 | PANEL 1 · ANC RECEIVER | text | – | – | – | get, set |

| Path | Label | Kind | Range | Unit | Step |  |
|---|---|---|---|---|---|---|
| `captions/enable` | M5040C · CAPTION | bool | true, false | – | – | get, set |
| `captions/send` | M5040C · SEND | bool | true, false | – | – | get, set |
| `captions/src` | M5040C · INPUT | text | – | – | – | get, set |

All of them, with their values now: `GET /api/params`.
<!-- /made:params -->

## Hooks and handles

<!-- made:hooks -->
### DSP and engine

Crate [`wbs-anc`](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src)

<details>
<summary>27 public items</summary>

| Public item | What it does |
|---|---|
| `const WIDTH: usize = 16` (`art`) | The number of columns in a row. |
| `const METERS: usize = 5` (`art`) | The METERS piece (the L and R of the main meters). |
| `const NAMES: [&str; 11] = ["FISH", "BALL", "TRAIN", "WAVE", "ROCKET", "METERS" …` (`art`) | The names of the pieces. |
| `const DANCE: usize = 10` (`art`) | The DANCE piece: a string of dancers that moves around. |
| `fn cells_for(decibels: f64) -> usize` (`art`) | Gives the number of cells lit on a METERS row for `db` decibels full scale: 3 decibels a cell, 14 cells from −42 to 0 decibels full scale. |
| `fn frame(piece: usize, tick: u64, lr: Option<(f64, f64)>) -> String` (`art`) | Gives piece `p` at step `t`: 32 characters, row one then row two. |
| `fn piece_at(seconds: u64, lane: u64) -> usize` (`art`) | Gives the piece that plays at `secs` (seconds since the epoch, or any clock). |
| `fn chat_group() -> Ipv4Addr` | Gives 239.40.&lt;host octet 4>.2: the room's group, beside the M5040G's .1. |
| `fn generator_sdp() -> String` | Gives the generator's SDP (ST 2110-40 / RFC 8331: smpte291/90000, its DID_SDID pairs, 100 frames a second). |
| `fn tc100(frames_today: u64) -> wbs_generators::ltc::Tc` | Gives the timecode of TC100 frame `n` of the UTC (Coordinated Universal Time) day, as the TCG (Timecode Generator) labels it. |
| `fn plug()` (`plugin`) | Registers the ANC plugin and declares its parameters. |
| `fn params() -> Vec<wbs_plugin::params::Param>` (`plugin`) | Gives the ANC parameters for the registry: anc/…. |
| `fn sdp_destination(sdp: &str) -> Option<(Ipv4Addr, u16)>` | Gives the (group, port) of the first m= line of an SDP. |
| `fn sdp_fps(sdp: &str) -> Option<u64>` | Gives the exactframerate of an SDP, rounded to whole frames (30000/1001 → 30). |
| `fn scte_group() -> Ipv4Addr` | Gives 239.40.&lt;host octet 4>.3: the group of the SCTE stream (the generator is .1 and the chat room .2). |
| `fn status() -> Value` | Gives the reply of GET /api/scte. |
| `fn would_start(body: &Map<String, Value>) -> bool` | Tells if this POST /api/scte body sends something (an order, the sequencer, the heartbeat, or the generator on). |
| `fn post(body: &Map<String, Value>) -> Result<Value, String>` | Applies POST /api/scte and gives the new status. |
| `const TC_NAME: &str = "TC100 UTC"` | The name of the timecode on the face and in the SDP. |
| `fn default_group() -> Ipv4Addr` | Gives 239.40.&lt;host octet 4>.1: the "40" of ST 2110-40, and a group that is special to this machine. |
| `fn tc_of(frames_today: u64, rate: Rate) -> Timecode` | Gives the timecode of a frame count since UTC midnight, at rate `r`. |
| `fn status() -> Value` | Gives the reply of GET /api/anc: the generator, the receiver and the ST 2110-40 sources that Discovery heard. |
| `fn devices() -> Vec<wbs_plugin::Device>` | Gives the generator and the receiver as devices of the plugin (GET /api/plugins): their group:port, and what the receiver takes. |
| `fn announce()` | Makes the announcements of the generator and the chat room current (none while off or refused). |
| `fn would_start(body: &Map<String, Value>) -> bool` | Tells if this POST /api/anc body starts a sender: the generator on (`gen.enable: true`), the chat room on (`chat.enable: true`) or a chat line (which turns the room on). |
| `fn post(body: &Map<String, Value>) -> Result<Value, String>` | Applies POST /api/anc to the generator and the receiver, saves the settings and gives the new status. |
| `fn start()` | Loads the saved settings, then starts the generator, receiver, chat room, song and SAP threads. |

</details>

Crate [`wbs-captions`](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/captions/src)

| Public item | What it does |
|---|---|
| `fn status() -> Value` | Gives the state for GET /api/captions. |
| `fn devices() -> Vec<wbs_plugin::Device>` | Gives the M5040C as a device: one input, the audio sent on and the captions. |
| `fn post(fields: &Map<String, Value>) -> Result<Value, String>` | Does one POST /api/captions, saves the settings and answers with the state. |
| `struct CaptionsPost` (`body`) | The POST /api/captions body. |
| `fn parse(fields: &Map<String, Value>) -> Result<CaptionsPost, String>` (`body`) | Reads a POST body, whole, before anything changes. |
| `fn plug()` | Plugs the M5040C into the host, and starts it 3 seconds later, when the MXL (Media eXchange Layer) engine is up. |
| `enum State` (`types`) | What the recognizer does now. |
| `struct CaptionRow` (`types`) | One caption row: a CEA-608 row of at most 32 characters. |
| `struct CaptionModel` (`types`) | A model that the captioner can use. |
| `struct Captions` (`types`) | The GET /api/captions reply: the settings, the recognizer, the two outputs and the rows of the last five minutes. |
| `const AUDIO_FLOW: &str = "wbs-captions-audio"` | The MXL flow of the audio sent on. |
| `const MAIN: &str = "wbs-flow-master-stereo"` | The input of a new captioner: the bus that the XTM's meters listen to. |
| `const KEEP_SECONDS: f64 = 300.0` | The seconds that a row is kept. |
| `fn purge(&mut self, now: f64)` (`CaptionerState`) | Drops the rows older than five minutes. |
| `fn say(&mut self, at: f64, end: f64, text: &str) -> Vec<Row>` (`CaptionerState`) | Adds the rows of one phrase said from `at` to `end`, and gives them. |
| `fn start()` | Brings back the settings and starts the threads. |

Crate [`wbs-speech`](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/speech/src)

<details>
<summary>27 public items</summary>

| Public item | What it does |
|---|---|
| `const RATE: usize = 16_000` (`cut`) | The rate that Whisper hears. |
| `struct Phrase` (`cut`) | One phrase: its audio (16 kilohertz mono) and the time of its first and last sample (unix seconds). |
| `fn join(&mut self, next: Phrase)` (`cut`, `Phrase`) | Adds the phrase that came after this one, with the quiet between them (at most half a second). |
| `struct Cutter` (`cut`) | The cutter. |
| `fn push(&mut self, audio: &[f32], now: f64) -> Vec<Phrase>` (`cut`, `Cutter`) | Takes audio that ends at the time `now`, and gives the phrases that it ended. |
| `struct To16k` (`cut`) | Changes a mono stream to 16 kilohertz with a windowed sinc (a low pass at 7.2 kilohertz). |
| `fn new(rate: u32) -> To16k` (`cut`, `To16k`) | Makes the converter from `rate` hertz. |
| `fn push(&mut self, input: &[f32]) -> Vec<f32>` (`cut`, `To16k`) | Takes a block and gives what it makes at 16 kilohertz. |
| `struct Model` (`model`) | A model: its name, the size and the SHA-256 of its weights. |
| `const MODELS: [Model; 6]` (`model`) | The models: three sizes, each for English only and for every language. |
| `fn of(size: &str, language: &str) -> &'static Model` (`model`, `Model`) | Gives the model for a size and a language. |
| `fn name(&self) -> String` (`model`, `Model`) | Gives its name at Hugging Face: "base.en", "base". |
| `fn dir(&self) -> PathBuf` (`model`, `Model`) | Gives its folder. |
| `fn here(&self) -> bool` (`model`, `Model`) | Tells if the whole model is on the disk. |
| `fn fetch(&self, go: &dyn Fn() -> bool, progress: &dyn Fn(f64)) -> Result<(), String>` (`model`, `Model`) | Downloads what is missing. |
| `const ROW: usize = 32` (`rows`) | The longest row: a CEA-608 row. |
| `fn rows_of(text: &str) -> Vec<String>` (`rows`) | Cuts a text into rows of at most ROW characters, between words (a longer word is cut). |
| `fn timed(at: f64, end: f64, text: &str) -> Vec<(f64, f64, String)>` (`rows`) | Gives the rows of a text said from `at` to `end`: (start, end, text) of each, by its share of the letters. |
| `const THREADS: usize = 4` (`whisper`) | The threads that the M5040C's recognizer may have. |
| `const CATCH_SECONDS: usize = 18` (`whisper`) | The phrases that wait go in one look, up to this many seconds. |
| `struct Ear` (`whisper`) | A loaded model. |
| `fn load(folder: &std::path::Path, language: &str) -> Result<Ear, String>` (`whisper`, `Ear`) | Loads the model in `folder` for `language` ("en", "fr"). |
| `fn hear(&mut self, pcm: &[f32]) -> Result<String, String>` (`whisper`, `Ear`) | Writes down what is said in `pcm` (16 kilohertz mono). |
| `fn clean(text: &str) -> String` (`whisper`) | Takes out what repeats (three times the same words in a row are said once), and gives "" when no letter is left. |
| `fn pool(most: usize) -> Option<rayon::ThreadPool>` (`whisper`) | Makes the pool that one Whisper thinks in: at most `most` threads and half the cores, at a low priority. |
| `const SIZES: [&str; 3] = ["tiny", "base", "small"]` | The model sizes, and the languages that the faces offer (Whisper's own codes). |
| `const LANGUAGES: [&str; 12] = ["en", "fr", "es", "de", "it", "pt", "nl" …` | – |

</details>

Crate [`wbs-anc-wire`](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/wire/src)

<details>
<summary>82 public items</summary>

| Public item | What it does |
|---|---|
| `struct Mark` (`destination`) | What a line has beside who, when and what. |
| `fn pack(ids: &[String]) -> String` (`destination`) | Puts ids in the short form: the numbers of each kind together, runs as `1-3`. |
| `fn unpack(short_form: &str) -> Vec<String>` (`destination`) | Reads the short form. |
| `fn room(name: &str, mark: &Mark) -> usize` (`destination`) | The bytes of text that fit in one record of `name` with `mark`. |
| `fn encode_marked(timed_record: &TimedRecord, mark: &Mark) -> Vec<u8>` (`destination`) | Gives the UDW (User Data Words) of a line with its mark. |
| `fn mark(udw: &[u8]) -> Mark` (`destination`) | Reads the mark of a record. |
| `const DID: u8 = 0x41` (`scte104`) | The data identifier of an SCTE 104 ANC (Ancillary data) packet. |
| `const SDID: u8 = 0x07` (`scte104`) | The secondary data identifier of an SCTE 104 ANC packet. |
| `const PAYLOAD_DESCRIPTOR: u8 = 0x08` (`scte104`) | The ST 2010 payload descriptor of a whole message in one packet. |
| `const MULTIPLE_OPERATION: u16 = 0xFFFF` (`scte104`) | The reserved word that begins a multiple_operation_message. |
| `enum SpliceType` (`scte104`) | What a splice_insert does (SCTE 104, splice_insert_type). |
| `fn of(number: u8) -> Option<SpliceType>` (`scte104`, `SpliceType`) | Gives the type of its number, or None. |
| `fn label(self) -> &'static str` (`scte104`, `SpliceType`) | Gives the name that the face and the log show: CUE OUT, CUE OUT NOW, CUE IN, CUE IN NOW, CANCEL. |
| `fn starts(self) -> bool` (`scte104`, `SpliceType`) | Tells if this type starts a break. |
| `fn ends(self) -> bool` (`scte104`, `SpliceType`) | Tells if this type ends a break. |
| `struct SpliceInsert` (`scte104`) | One splice_request_data: the order to leave the programme for a break, or to return. |
| `struct Segmentation` (`scte104`) | One insert_segmentation_descriptor_request_data (SCTE 35 segmentation_descriptor): what a time_signal means. |
| `enum Operation` (`scte104`) | One operation of a message. |
| `enum Timestamp` (`scte104`) | When the message says the splice happens. |
| `struct Message` (`scte104`) | One SCTE 104 multiple_operation_message. |
| `fn of(message_number: u8, operation: Operation) -> Message` (`scte104`, `Message`) | Gives a message of one operation, protocol 0, no timestamp. |
| `enum DecodeError` (`scte104`) | – |
| `fn user_data_words(message: &Message) -> Vec<u8>` (`scte104`) | Gives the user data words of the ANC packet that carries a message. |
| `fn read_user_data_words(words: &[u8]) -> Result<(Message, u16), DecodeError>` (`scte104`) | Reads the user data words of an SCTE 104 packet. |
| `fn encode(message: &Message) -> Vec<u8>` (`scte104`) | Gives the bytes of a message (without the ST 2010 payload descriptor). |
| `fn decode(bytes: &[u8]) -> Result<(Message, u16), DecodeError>` (`scte104`) | Reads the bytes of a message. |
| `fn segmentation_name(type_identifier: u8) -> &'static str` (`scte104`) | Gives the name of a segmentation_type_id (SCTE 35 table 22), or "" when it is not one. |
| `fn segmentation_starts(type_identifier: u8) -> bool` (`scte104`) | Tells if a segmentation_type_id starts something (its end is the next code), ends it, or neither. |
| `fn segmentation_end_of(type_identifier: u8) -> Option<u8>` (`scte104`) | Gives the code that ends what `type_identifier` starts, or None when it starts nothing. |
| `const REPEATS: u8 = 5` (`queue`) | How many times each record goes, and each how many ticks. |
| `struct Queue` (`queue`) | What waits to go out: the records (with the sends left) and the CEA-608 pairs. |
| `const fn new() -> Queue` (`queue`, `Queue`) | Makes an empty queue. |
| `fn push(&mut self, timed_record: TimedRecord)` (`queue`, `Queue`) | Adds a row. |
| `fn clear(&mut self)` (`queue`, `Queue`) | Forgets what waits. |
| `fn is_empty(&self) -> bool` (`queue`, `Queue`) | Tells if nothing waits. |
| `fn tick(&mut self) -> Vec<AncPacket>` (`queue`, `Queue`) | Gives the ANC (ancillary data) packets of this tick, 25 a second (none: nothing to say). |
| `struct AncPacket` (`st2110_40`) | One ST 291 ANC packet. |
| `struct Decoded` (`st2110_40`) | A received ANC packet, with the result of its parity and checksum checks. |
| `fn word10(value: u8) -> u16` (`st2110_40`) | Gives the 10-bit word of an 8-bit value: b8 even parity, b9 its complement. |
| `fn parity_ok(word: u16) -> bool` (`st2110_40`) | Tells if the parity of this 10-bit word is correct. |
| `fn checksum(words: &[u16]) -> u16` (`st2110_40`) | Gives the checksum word of these 10-bit words: the 9-bit sum, b9 = !b8. |
| `fn payload(extended_sequence_number: u16, field: u8, packets: &[AncPacket]) -> Vec<u8>` (`st2110_40`) | Gives the RFC 8331 payload (no RTP header) of these ANC packets. |
| `struct Payload` (`st2110_40`) | A payload that was read: its header and the ANC packets, each with its parity and checksum results. |
| `fn parse_payload(bytes: &[u8]) -> Option<Payload>` (`st2110_40`) | Reads an RFC 8331 payload (after the RTP header). |
| `const RTP_HEADER: usize = 12` (`st2110_40`) | The length of an RTP header with no CSRC and no extension. |
| `fn rtp_header(marker: bool, payload_type: u8, sequence: u16, timestamp: u32, ssrc: u32) -> [u8; 12]` (`st2110_40`) | Gives a 12-byte RTP header (version 2). |
| `type Rtp<'a> = (bool, u8, u16, u32, u32, &'a [u8])` (`st2110_40`) | The header fields of an RTP packet and its payload (after the CSRCs and the extension, with no padding). |
| `fn parse_rtp(packet: &[u8]) -> Option<Rtp<'_>>` (`st2110_40`) | Reads an RTP packet: (marker, payload type, sequence, timestamp, ssrc, payload). |
| `struct Rate` (`st2110_40`) | A frame rate: numerator / denominator, nominal whole frames, drop-frame timecode. |
| `fn nominal(&self) -> u32` (`st2110_40`, `Rate`) | Gives the rate rounded up to whole frames (29.97 → 30). |
| `fn drop_frame(&self) -> bool` (`st2110_40`, `Rate`) | Tells if the rate uses drop-frame timecode (29.97, 59.94). |
| `fn cdp_code(&self) -> u8` (`st2110_40`, `Rate`) | Gives the CEA-708 cdp_frame_rate code (29.97 for an unknown rate). |
| `fn label(&self) -> String` (`st2110_40`, `Rate`) | Gives the rate as text ("25", "29.97"). |
| `struct Timecode` (`st2110_40`) | Timecode: hours, minutes, seconds, frames, drop-frame. |
| `const ATC_DID: u8 = 0x60` (`st2110_40`) | The DID of SMPTE ST 12-2 ATC (DID 0x60, SDID 0x60). |
| `const ATC_SDID: u8 = 0x60` (`st2110_40`) | The SDID of ST 12-2 ATC. |
| `fn atc_udw(timecode: Timecode) -> Vec<u8>` (`st2110_40`) | Gives the 16 ATC UDWs of a timecode (DBB1 = ATC_LTC, no binary groups). |
| `fn atc_from_word(bits: &[bool; 80]) -> Vec<u8>` (`st2110_40`) | Gives the ATC of an LTC (Linear Timecode) word as the TCG (Timecode Generator) writes it (bits 0-63, one nibble in each UDW, DBB1 ATC_LTC). |
| `fn atc_sub(udw: &[u8]) -> u8` (`st2110_40`) | Gives the frame in its group at the high rates: bit 27 (1) and bit 43 (2) of the word. |
| `fn atc_read(udw: &[u8]) -> Option<Timecode>` (`st2110_40`) | Reads the timecode from 16 ATC UDWs. |
| `const CDP_DID: u8 = 0x61` (`st2110_40`) | The DID of the CEA-708 caption distribution packet (DID 0x61, SDID 0x01), which carries the CEA-608 field 1 bytes. |
| `const CDP_SDID: u8 = 0x01` (`st2110_40`) | The SDID of the CEA-708 CDP. |
| `fn odd(byte: u8) -> u8` (`st2110_40`) | Gives a CEA-608 byte with odd parity in b7. |
| `fn cdp(rate: Rate, sequence: u16, field_one_pair: [u8; 2]) -> Vec<u8>` (`st2110_40`) | Gives a CEA-708 CDP with one CEA-608 field 1 pair, a null field 2 pair and DTVCC padding, with its checksum. |
| `fn cdp_read(udw: &[u8]) -> Option<(u16, bool, Vec<[u8; 2]>)>` (`st2110_40`) | Reads a CDP: its sequence counter, if its checksum is correct, and its valid field 1 608 byte pairs (with no parity). |
| `const TEXT_DID: u8 = 0x50` (`st2110_40`) | The DID of the user's metadata (DID 0x50, SDID 0x01: the "user application" type 2 range of ST 291). |
| `const TEXT_SDID: u8 = 0x01` (`st2110_40`) | The SDID of the user's metadata. |
| `const CHAT_SDID: u8 = 0x02` (`st2110_40`) | The SDID of an M5040T chat line (DID 0x50, SDID 0x02, the same user range as the metadata). |
| `fn name_of(did: u8, sdid: u8) -> &'static str` (`st2110_40`) | Gives the name of a DID / SDID. |
| `const DEFAULT_PORT: u16 = 5040` | The default UDP (User Datagram Protocol) port: 5040 ("-40"). |
| `const FPS: u64 = 100` | TC100: 100 frames a second. |
| `const PT: u8 = 100` | The RTP (Real-time Transport Protocol) payload type of the packets. |
| `const MAXIMUM_NAME_BYTES: usize = 32` | The most bytes of a name in a packet. |
| `const MAXIMUM_USER_DATA_WORDS: usize = 255` | The most bytes of a whole UDW (User Data Words; ST 291 Data_Count is 8 bits). |
| `const FORMAT: u8 = 1` | The first byte of a chat UDW: the format of its fields. |
| `const FIXED: usize = 1 + (2 + 4) + (2 + 4) + (2 + 8) + 2 + 2` | The bytes of a record before its name and text: the format byte, SENDER, SEQUENCE, TIME, and the tag and length of NAME and TEXT. |
| `fn grain_of(packets: &[AncPacket]) -> Vec<u8>` | Gives the MXL grain of these ANC packets: their RFC 8331 payload from the Length field on (the SDK (Software Development Kit) does not store the RTP header and … |
| `fn chat_packets(payload: &[u8]) -> Vec<AncPacket>` | Gives the chat packets (50 / 02, good checksum) of an RFC 8331 payload. |
| `fn grain_packets(grain: &[u8]) -> Vec<AncPacket>` | Gives the chat packets of one MXL grain (the payload from its Length field on). |
| `fn cut(text: &str, maximum_bytes: usize) -> &str` | Cuts a string to at most `max` bytes, on a character. |
| `struct TimedRecord` | One chat line on the wire, as its metadata fields: who (SENDER, NAME), its number (SEQUENCE), when (TIME) and what (TEXT; empty = presence). |
| `fn encode(timed_record: &TimedRecord) -> Vec<u8>` | Gives the UDW of a chat line: the format byte, then SENDER, SEQUENCE, TIME, NAME and (when there is text) TEXT. |
| `fn decode(udw: &[u8]) -> Option<TimedRecord>` | Reads the UDW of a chat line. |
| `fn caption_burst(text: &str) -> Vec<[u8; 2]>` | Gives the CEA-608 pairs of one caption row: roll-up 2 rows and a carriage return, then the text. |
| `fn out_socket() -> std::io::Result<UdpSocket>` | Opens the generator's UDP socket: multicast TTL (Time To Live; WBS_AES67_TTL, default 16), loopback on, the host's interface. |

</details>

Crate [`wbs-anc`](https://github.com/WardBeckSystems/M5040-ANC.WBSps.ca/tree/main/rust/src)

| Public item | What it does |
|---|---|
| `const W: usize = 16` (`art`) | The number of columns in a row. |
| `const METERS: usize = 5` (`art`) | The METERS piece (the L and R of the main meters). |
| `const NAMES: [&str; 11] = ["FISH", "BALL", "TRAIN", "WAVE", "ROCKET", "METERS" …` (`art`) | The names of the pieces. |
| `const DANCE: usize = 10` (`art`) | The DANCE piece: a string of dancers that moves around. |
| `fn cells_for(db: f64) -> usize` (`art`) | Gives the number of cells lit on a METERS row for `db` dBFS: 3 dB a cell, 14 cells from −42 to 0 dBFS. |
| `fn frame(p: usize, t: u64, lr: Option<(f64, f64)>) -> String` (`art`) | Gives piece `p` at step `t`: 32 characters, row one then row two. |
| `fn piece_at(secs: u64, lane: u64) -> usize` (`art`) | Gives the piece that plays at `secs` (seconds since the epoch, or any clock). |
| `fn chat_group() -> Ipv4Addr` | Gives 239.40.&lt;host octet 4>.2: the room's group, beside the M5040G's .1. |
| `fn gen_sdp() -> String` | Gives the generator's SDP (ST 2110-40 / RFC 8331: smpte291/90000, its DID_SDID pairs, 100 frames a second). |
| `fn tc100(n: u64) -> wbs_generators::ltc::Tc` | Gives the timecode of TC100 frame `n` of the UTC day, as the TCG labels it. |
| `fn plug()` (`plugin`) | Registers the ANC plugin and declares its parameters. |
| `fn params() -> Vec<wbs_plugin::params::Param>` (`plugin`) | Gives the ANC parameters for the registry: anc/…. |
| `fn sdp_dest(sdp: &str) -> Option<(Ipv4Addr, u16)>` | Gives the (group, port) of the first m= line of an SDP. |
| `fn sdp_fps(sdp: &str) -> Option<u64>` | Gives the exactframerate of an SDP, rounded to whole frames (30000/1001 → 30). |
| `const TC_NAME: &str = "TC100 UTC"` | The name of the timecode on the face and in the SDP. |
| `fn default_group() -> Ipv4Addr` | Gives 239.40.&lt;host octet 4>.1: the "40" of ST 2110-40, and a group that is special to this machine. |
| `fn tc_of(frames_today: u64, r: Rate) -> Tc` | Gives the timecode of a frame count since UTC midnight, at rate `r`. |
| `fn status() -> Value` | Gives the reply of GET /api/anc: the generator, the receiver and the ST 2110-40 sources that Discovery heard. |
| `fn devices() -> Vec<wbs_plugin::Device>` | Gives the generator and the receiver as devices of the plugin (GET /api/plugins): their group:port, and what the receiver takes. |
| `fn announce()` | Makes the announcements of the generator and the chat room current (none while off or refused). |
| `fn would_start(o: &Map<String, Value>) -> bool` | Tells if this POST /api/anc body starts a sender: the generator on (`gen.enable: true`), the chat room on (`chat.enable: true`) or a chat line (which turns the room on). |
| `fn post(o: &Map<String, Value>) -> Result<Value, String>` | Applies POST /api/anc to the generator and the receiver, saves the settings and gives the new status. |
| `fn start()` | Loads the saved settings, then starts the generator, receiver, chat room, song and SAP threads. |

### Face

| Export | File | What it is |
|---|---|---|
| `const SEATS` | [web/anc.ts](web/anc.ts) | The talkers' seats beside mine. |
| `const fresh` | [web/anc.ts](web/anc.ts) | Gives an empty reply (all off, no Tap). |
| `const say` | [web/anc.ts](web/anc.ts) | Says a line in the chat room (it turns the room on). |
| `const setSeat` | [web/anc.ts](web/anc.ts) | Sets one seat (0-4) and leaves the others: a typed address, a pick from the list, the person it keeps, or a label. |
| `const anc` | [web/anc.ts](web/anc.ts) | The one state of the ANC face. |
| `captionsRows(host)` | [web/captions-face.ts](web/captions-face.ts) | Draws the rows into the list: a new row comes at the foot, an old one goes from the top, and the others stay. |
| `captionsHtml()` | [web/captions-face.ts](web/captions-face.ts) | Gives the HTML of the M5040C. |
| `captionsClick(clickEvent, draw)` | [web/captions-face.ts](web/captions-face.ts) | Handles a click on the M5040C. |
| `captionsApi(hovered)` | [web/captions-face.ts](web/captions-face.ts) | Gives the API (Application Programming Interface) call of an M5040C control, for the API hover. |
| `captionsTick(host)` | [web/captions-face.ts](web/captions-face.ts) | Writes only what moves between two draws. |
| `const captions` | [web/captions.ts](web/captions.ts) | The one state of the captioner. |
| `class AncView` | [web/index.ts](web/index.ts) | The ANC bucket in the XTM (Ward-Beck XTM console): draws the two modules and handles their clicks. |
| `const scte` | [web/scte.ts](web/scte.ts) | – |
| `class ScteView` | [web/scte.ts](web/scte.ts) | The view of the SCTE bucket. |

`data-*` handles (the code looks for them): `data-acc`, `data-acc-row`, `data-acc-state`, `data-anc-addr`, `data-anc-chat`, `data-anc-clear`, `data-anc-edit`, `data-anc-gen`, `data-anc-me`, `data-anc-pick`, `data-anc-rx`, `data-anc-seat`, `data-anc-seat-name`, `data-anc-src`, `data-rack-align`, `data-scte-address`, `data-scte-choice`, `data-scte-heartbeat`, `data-scte-rx`, `data-scte-sequence`, `data-scte-sequencer`, `data-scte-signal`, `data-scte-splice`, `data-scte-text`, `data-scte-type`, `data-values`, `data-words`.

`data-*` marks (the face writes them; the XTM's shell or CSS reads them): `data-card`, `data-rack-units`, `data-scte-break`, `data-scte-state`, `data-title`.
<!-- /made:hooks -->

## Build with it

<!-- made:build -->
The crate `wbs-anc` is a member of the workspace of the [Ward-Beck Audio Tap](https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap), where this repo is `modules/ANC.WBSps.ca`. It builds there, not alone. Another crate of the workspace uses it with:

```toml
[dependencies]
wbs-anc = { path = "../../ANC.WBSps.ca/rust" }
```

The example [rust/examples/use_it.rs](rust/examples/use_it.rs):

```rust
//! Writes one line of text as an ST 2110-40 payload, and reads it back.
use wbs_anc_wire::{decode, encode, st2110_40::*, TimedRecord};

fn main() {
    let line = TimedRecord { sender: 1, sequence: 1, time_milliseconds: 0, name: "STUDIO".into(), text: "STAND BY".into() };
    let packet = AncPacket { c: false, line: 12, hoffset: 0, stream: None, did: TEXT_DID, sdid: CHAT_SDID, udw: encode(&line) };
    // These bytes go after the RTP (Real-time Transport Protocol) header (st2110_40::rtp_header).
    let bytes = payload(0, 0, &[packet]);
    let back = parse_payload(&bytes).expect("a whole payload");
    assert!(back.packets[0].checksum_ok);
    assert_eq!(decode(&back.packets[0].packet.udw), Some(line));
    println!("{} bytes, DID {:02X} SDID {:02X}", bytes.len(), TEXT_DID, CHAT_SDID);
}
```

Build and test:

```sh
git clone --recurse-submodules https://github.com/WardBeckSystems/Ward-Beck-Audio-Tap && cd Ward-Beck-Audio-Tap
cargo test -p wbs-anc -p wbs-captions -p wbs-speech -p wbs-anc-wire
cargo run -p wbs-anc --example use_it

# the face, in the XTM
git clone --recurse-submodules https://github.com/WardBeckSystems/XTM.WBSps.ca && cd XTM.WBSps.ca
npm install && npx vite
```
<!-- /made:build -->

## Reuse it

<!-- made:reuse -->
- **As a Tap plugin**: `wbs-anc` plugs into the Audio Tap. Put it in the dependencies of `host/`; the host finds its `plug()`. Leave it out, and the Tap runs without it.
- **As a Tap plugin**: `wbs-captions` plugs into the Audio Tap. Put it in the dependencies of `host/`; the host finds its `plug()`. Leave it out, and the Tap runs without it.
- **As a Tap plugin**: `wbs-speech` plugs into the Audio Tap. Put it in the dependencies of `host/`; the host finds its `plug()`. Leave it out, and the Tap runs without it.
- **As a Tap plugin**: `wbs-anc-wire` plugs into the Audio Tap. Put it in the dependencies of `host/`; the host finds its `plug()`. Leave it out, and the Tap runs without it.
- **As a face**: the XTM mounts this repo as `ANC.WBSps.ca/`. The face imports the parts that it shares (the module shell, the dot screens) from the `src/` of the XTM, so it runs inside the XTM or a page with that folder. The XTM uses it so (`src/app.ts`):

  ```ts
  mountLazy(document.getElementById('scteStage'), () => import('../ANC.WBSps.ca/web/scte'), (loaded, element) => new loaded.ScteView(element).build());
  ```
- **Licence**: Apache 2.0 ([LICENSE](LICENSE), [NOTICE](NOTICE)). Keep the notices. Ward-Beck Systems is a trademark; the licence does not cover the name.
<!-- /made:reuse -->

- **The wire format:** the crate `wbs-anc-wire` (`rust/wire`) writes and reads ST 2110-40 packets, timecode, caption pairs
  and text lines. See `rust/examples/use_it.rs`.
- **Speech to text:** the crate `wbs-speech` (`rust/speech`) cuts audio into phrases, runs Whisper and gives timed caption
  rows. The M5040C and the C303 are built on it.
- **In the Tap:** `wbs_anc::plug()` adds the generator, the receiver and the chat room, and `wbs_captions::plug()` adds the
  captioner. The crates take their versions from the Tap's workspace.
- **As a face:** `AncView` in `web/index.ts` draws the four modules into an element.
- It is not a plugin for an audio program, and not an insert.

## Test

<!-- made:test -->
The tests and the procedure by hand: [TEST.md](TEST.md). From the XTM's folder:

```sh
node tools/module-test.mjs ANC.WBSps.ca
```
<!-- /made:test -->

## SCTE triggers (the SCTE bucket)

The SCTE (Society of Cable Telecommunications Engineers) bucket sends and judges SCTE 104 triggers: a cue out to an ad break, a cue in, a time signal with a segmentation type. They ride in ST 2110-40 ancillary packets, DID (Data Identifier) 0x41, SDID (Secondary Data Identifier) 0x07, on line 13, to `239.40.<host octet 4>.3:5040`. Why: user, 2026-12-22, "a new bucket that handles SCTE triggers, a receiver to test things and validate and also a few generators".

| Module | Does |
|---|---|
| M5041S SPLICE | `splice_insert` orders on square push buttons: CUE OUT, CUE OUT NOW, CUE IN, CUE IN NOW, CANCEL. BREAK length, PRE-ROLL and AUTO RETURN knobs. Each CUE OUT takes a new event number. |
| M5041T SIGNAL, M5041P PROGRAMME | `time_signal` + `segmentation_descriptor`, one push button for each type of SCTE 35 table 22 (the provider AD START is a large red button): M5041T provider and distributor (advertisement, placement opportunity, promo) with a LENGTH knob; M5041P programme, chapter, break, unscheduled, content identification with UPID (Unique Program Identifier). SEND sends the lit trigger again; CANCEL cancels it. |
| M5041B BREAKS | SEQUENCE and HEARTBEAT are OFF / ON knobs; BREAK and EVERY are detented knobs. SEQUENCE: a CUE OUT for BREAK seconds, then the CUE IN, again each EVERY seconds. HEARTBEAT: a `splice_null` each second. Shows the clock to the next break, and the last lines sent. |
| M5041R RECEIVER | The RECEIVE knob joins GROUP:PORT, reads each packet and judges it. |

Each message goes out three times, 20 ms apart (UDP (User Datagram Protocol) can lose one); the repeats carry the message number, so the receiver counts them once. With nothing to send the stream runs on, an RTP packet with no ANC packet each 40 ms.

### What the receiver judges

OK, WARN or FAIL, with the reasons on the line (hover it).

| Finding | Verdict |
|---|---|
| ST 291 parity or checksum wrong; message not readable; `message_size` not the bytes; `protocol_version` or `SCTE35_protocol_version` not 0 | FAIL |
| a message that begins with an operation that only changes an order (a descriptor, a tier, a time): a message begins with an order | FAIL |
| message number used again with other content inside 2 s | FAIL |
| segmentation UPID type and length disagree; segment number past the count | FAIL |
| a break 5 s past its duration with no CUE IN and no auto return (said once) | FAIL |
| normal CUE OUT or CUE IN with a pre-roll under 4000 ms (the answer of an injector is 122, and it sends its message all the same) or 0; CUE OUT NOW with a pre-roll; no duration and no auto return; `auto_return` on with a 0 duration (it counts only with a duration) | WARN |
| CUE OUT while a break is open; CUE IN with no open break; CUE IN naming another event; the break ran 2 s off its duration | WARN |
| a splice with a timestamp whose moment, with the pre-roll, is over by more than 18.5 s; a VITC (Vertical Interval Timecode) timestamp that is no time of day; `UTC_microseconds` over a second; a GPI (General Purpose Interface) edge that is not 0 or 1 | FAIL |
| a UTC (Coordinated Universal Time) timestamp that counts from 1970 (read as the sender means it); a moment that is over by up to 18.5 s (late, or a sender without the 18 leap seconds); a `time_signal` whose moment is over | WARN |
| a split message with a part missing, over 4096 bytes, or not finished in 1 s | FAIL |
| a tier over 12 bits; no DTMF (dual-tone multi-frequency) keys, over seven, or a key that is not 0 to 9, *, #, A to D; inserted descriptors that are not as many as their count; sub-segment number past the count | FAIL |
| a timestamp that cannot be placed (a day or more away, VITC with no timecode in the stream, GPI): counted from the arrival | WARN |
| a descriptor or a tier with no order before it; a time descriptor over 30 s from the time here, or after a proprietary command; DTMF keys A to D; tones that end longer before the splice than its pre-roll; sub-segment fields on a type that has none | WARN |
| event number used before; CANCEL of an event never seen; unknown operation; `time_signal` with no descriptor; unknown segmentation type; an end with no start | WARN |

Each message may be whole in one packet or split over several (ST 2010 payload descriptor 0x0C, 0x0E, 0x0A). The judge remembers at most 1024 events and 1024 open segments, each for a day; the oldest goes first, and `forgotten` counts those that went early. No CLEAR is needed.

The receiver also counts messages, repeats, OK, WARN, FAIL and RTP sequence gaps, shows the open break and its clock, and lists the other DID / SDID that came on the stream. The judge (`rust/src/scte.rs` `Judge`) holds no socket and no clock: its tests run on messages.

API (application programming interface): `GET /api/scte`; `POST /api/scte` `{"generator": {"enable", "heartbeat", "splice": {"action": "cue_out|cue_out_now|cue_in|cue_in_now|cancel", "duration_seconds", "pre_roll_milliseconds", "auto_return", "event_identifier", "additions"}, "segment": {"type_identifier", "duration_seconds", "pre_roll_milliseconds", "upid", "cancel", "event_identifier", "sub_segment_number", "sub_segments_expected", "additions"}, "proprietary": {"identifier", "command", "data"}, "sequencer": {"enable", "break_seconds", "every_seconds", "pre_roll_milliseconds"}}, "receiver": {"enable", "group", "port", "clear"}, "listener": {"enable", "interface", "port", "clear"}, "connection": {"address", "port", "automation_system_index", "splice_process_identifier_index", "connect"}}`. An install profile that allows no transmitter refuses the generator's orders and the connection.

### What the generators send beside an order

A splice and a segment take `additions`, and each addition is one more operation in the same message, after its order (`rust/src/scte_additions.rs`). The faces do not show them; they are in the API only.

| In `additions` | Operation | Refused |
|---|---|---|
| `"tier": 0 to 4095` | `insert_tier_data` 0x010F | over 12 bits |
| `"avail_identifiers": [numbers of 32 bits]` | `insert_avail_descriptor_request_data` 0x010A | none, or over 255 |
| `"tones": {"keys": "12*#", "pre_roll_tenths"}` | `insert_DTMF_descriptor_request_data` 0x0109. With no `pre_roll_tenths` the tones get the pre-roll of the order. | no key, over 7 keys, a key that is not 0 to 9, `*`, `#` or A to D |
| `"descriptors": ["hexadecimal digits of one whole descriptor"]` | `insert_descriptor_request_data` 0x0108 | a descriptor whose second byte is not the number of bytes after it |
| `"time": true` or `{"tai_seconds", "tai_nanoseconds", "utc_offset"}` | `insert_time_descriptor` 0x0110. `true` is the time here. | a billion nanoseconds or more, seconds over 48 bits |

`"proprietary": {"identifier", "command", "data"}` in `generator` sends `proprietary_command_request_data` 0x010C as an order of its own: `identifier` is the 32-bit number of the maker, `command` is 0 to 255, `data` is hexadecimal digits.

An unknown key in `additions` is refused. A message that does not fit in one ancillary packet (254 bytes) is refused: the generators send no split message. When a request is refused, nothing is sent and no event number is used. The sequencer and the heartbeat send no addition.

### SCTE 104 over TCP

SCTE 104 also has a session over TCP (Transmission Control Protocol), port 5167: `init_request`, `alive_request`, and an answer to each order. The module has both ends. The listener is the TCP group of the M5041R face (LISTEN), and the connection is the INJECTOR group of the M5041B face (CONNECT). Each face shows its address and does not set it: the addresses, the indexes and the listener's CLEAR are in the API only (the console takes no new native text field). `anc.json` keeps where the listener listens (`interface`, `port`) and which injector the connection names (`address`, `port` and the two indexes). It does not keep `enable` or `connect`: after each start the listener is off and the connection is closed.

| End | Does |
|---|---|
| `listener` (the injector's end, `rust/src/scte_listener.rs`) | Waits for an automation system, answers it, and judges its orders with the rules above; each order gets an `inject_response` with the SCTE 104 result (121 bad parameter, 122 too late or pre-roll too small, 125 unknown operation with the operation in the result extension, 127 another version …). It makes no SCTE 35 and splices nothing, so it sends no `inject_complete_response` (section 9.6.3). One injector, named by the `DPI_PID_index` of `init_request`, has one automation system at a time: a second gets result 110. **Off** until `enable`; on 127.0.0.1 until `interface` names the address of one interface (0.0.0.0 is refused). At most 4 connections, 4096 bytes a message, 120 s without a whole message. |
| `connection` (the automation system's end, `rust/src/scte_connection.rs`) | Sends each order of the generators to an injector or a splicer too, and logs its answers. It opens only with `"connect": true`, and never again by itself: not after a fault, not after a restart. An order given while it is not open is not kept for later. An `alive_request` goes each 10 s, and at once after an order with no answer in 5 s; 5 s without an answer to it closes the connection. |

### What it rests on

The layouts and the rules are checked against ANSI/SCTE 104 2023; each file names its tables and sections. The captures of [wireshark-scte](https://github.com/m1tk4/wireshark-scte) (MIT licence) are read by the tests. Not tried with a real injector, splicer or automation system.

- **Time.** The seconds of `time()` and of a UTC timestamp count from 6 January 1980 with the leap seconds counted in (sections 12.4.1 and 12.5.1): 18 since 2017, a constant in `rust/wire/src/scte104/time.rs`. `UTC_microseconds` has steps of 256 microseconds. A count from 1970 is not in the standard; one capture has it, so the judge reads it as the sender means it and says WARN. Some senders leave the leap seconds out: the judge cannot tell that from an order that is 18 s late, so it says WARN and not FAIL up to there.
- **The pre-roll** counts from the moment that the message is processed: the moment of its timestamp, or its arrival (sections 8.2.3.4 and 9.8.1.1). The shortest that is not 0 is 4000 ms, for a `splice_request` (section 12.3).
- **What belongs to what.** A message begins with an order (`splice_request`, `splice_null`, `time_signal`, a proprietary command). Each descriptor, tier or time after it changes the order before it (sections 8.2.3.1 and 8.3.1, table 8-4).
- **Not read from a standard:** the ST 2010 payload descriptor and split messages (as libklvanc has them), and the meaning of the fields of the time descriptor and of the DTMF keys in SCTE 35 (SCTE 104 names SCTE 35 for them).
- **Kept as bytes:** `insert_audio_descriptor` 0x0111, `insert_audio_provisioning` 0x0112, `insert_alternate_break_duration` 0x0113 and the schedule, component and encryption operations. The optional `not_an_entry_flag` of a `splice_request` is read and not kept.

## Closed captions

The user asked for it (user, 2026-12-14: "build a rust audio to closed captions", "use an open source voice to text
library in rust", "these can be a bit delayed", "a loudness anc overlay").

```text
INPUT (MXL flow) -> 16 kHz mono -> phrases -> Whisper -> rows of 32 characters -> ANC
       \-> wbs-captions-audio (the same audio, sent on)
```

- **The recognizer** is OpenAI's open-source Whisper (MIT), run by [candle](https://github.com/huggingface/candle)
  (Apache 2.0 / MIT), all in Rust, on the CPU: at most half the cores (max. 4), at a low priority. No audio leaves the
  machine.
- **The model** (TINY 151 MB, BASE 290 MB, SMALL 967 MB; English, or every language) is downloaded from
  huggingface.co with `curl` the first time that CAPTION is on with it (from one fixed revision, every file checked by
  its SHA-256), and kept in
  `models/whisper-<name>` beside the Tap's log.
- **A phrase** ends after 0.4 s of quiet, or is cut at its quietest place after 5 s. Music and noise that Whisper is not
  sure of give no row, but a sung line or a noisy place can give wrong words: it is a machine's hearing.
- **Speed:** BASE needs about 1 s for a phrase and SMALL about 3 s on a busy 6-core PC; TINY is the fastest and hears
  worst. The decoder has a memory (`decoder.rs`), so each word costs one step. When it falls behind, it takes the phrases
  that wait (up to 18 s) in one look.
- **Each row is ANC twice:** a timed record (DID 50 / SDID 02, the M5040T's fields, NAME `CAPTIONS`, TIME = when it was
  said, sent five times) and CEA-608 pairs in a CDP (DID 61 / SDID 01, 25 a second).
- **Where it goes:** the MXL data flow `M5040C CAPTIONS` (when libmxl is installed), and while SEND is on also
  `239.40.<host octet 4>.3:5040`, announced over SAP. The Tap refuses SEND while the install profile allows no
  transmitter.
- **Reception:** the Tap reads the MXL flow back. A row is `heard` (green) when its record came in, and only then does
  the loudness chart show it.
- The rows stay five minutes, in memory only. No text goes to the log or the disk.
- With SEND off and no page open, the Tap sleeps and the captioner sleeps with it. SEND keeps the Tap awake.

```
GET  /api/captions   {enable, send, src, state, size, lang, rows: [{seq, at, end, heard, tc, text}], ...}
POST /api/captions   {"enable": true, "send": false, "src": "<MXL flow>", "size": "tiny|base|small", "lang": "en", "clear": true}
```

| M5040C control | What it does |
|---|---|
| INPUT | The MXL flow that it listens to. The lamp is green while there is sound. |
| WHISPER | OFF, DOWNLOAD %, LOADING, LISTENING, WRITING, or the fault. The tooltip gives the delay. |
| MODEL, LANGUAGE | Lists. A larger model hears better and works harder. |
| CAPTION | Speech to text on or off. |
| SEND | The captions to the network too. |
| CAPTIONS | The rows, newest at the foot, with the time that each was said (UTC). CLEAR takes them away. |

## Intercom receivers and the other request bodies

Each M7886 announcer turret and each M7880 panel has a read-only ANC receiver. It shows the last chat line, metadata
or caption from its address. SDP means Session Description Protocol; SAP means Session Announcement Protocol.

`POST /api/anc` takes one or more of these objects:

| Object | Keys |
|---|---|
| `gen` | `enable`, `tc`, `cc`, `meta`, `meters`, `art`, `caption`, `text`, `port` |
| `rx` | `enable`, `src`, `group`, `port`, `clear` |
| `chat` | `enable`, `mxl`, `name`, `line`, `seats`, `clear` |
| `say` | `id`, `to`, `text` (spoken words from a captioner) |
| `panels` | `{"<id>": {"addr", "line", "to"}}`, with `<id>` `stn1` … `stn8` or `pnl1` … `pnl8` |

## MIDI 2.0

The draft profile is [midi/README.md](midi/README.md) and [midi/profile.json](midi/profile.json) (generated): `anc`
(bucket MOIP, profile `7D 00 00 10 01`) and `captions` (bucket MXL, profile `7D 00 00 11 01`). The SCTE modules have
no parameters in the profile. MIDI means Musical Instrument Digital Interface.

## Install and deploy

This repository does not install alone.

- **Engine:** build the Audio Tap, which contains these crates (`modules/ANC.WBSps.ca`). Start the new Tap.
- **Face:** the XTM build (`npm run build` in the XTM) contains it. The XTM maintainer publishes the XTM with
  `python3 deploy.py`.
- **MXL data flows** need libmxl on the computer of the Tap. **Captions** download a Whisper model at the first use.

## MXL

The room writes each talker's chat ANC as an MXL data flow (issue #1: "ANC being written and created as MXL flows"):
one flow for me and one for each network seat, six for the full room. Each flow is `urn:x-nmos:format:data`,
`video/smpte291`, 100 grains a second (TC100), in the domain `domain-wbs-anc` under the MXL root, with 2 s of history.
A grain is the frame's RFC 8331 payload from its Length field on (the SDK stores no RTP header and no extended
sequence number), with only the 50 / 02 chat packets. My flow gets each frame that I send (each line ten times, and the
presence each second); a seat's flow gets each frame heard on that seat. The flow ids are fixed, made from the host
address and the seat (`adc40:<host>:me`, `adc40:<host>:seat-2` … `seat-6`), so their readers find them again after a
restart. The labels are `M5040T <MY NAME>` and `M5040T SEAT <n> <talker>`.

A seat on an MXL data flow (`mxl:<flow id>`) reads the flow's new grains each 100 ms, from its head on, and drops the
repeats by the sequence as a network seat does. Its lines are logged the same way; it is not written to a flow again.
Any `video/smpte291` flow on this machine can be a seat, for example another room's flow, or this room's own flow for
a test on one box.

The writes and reads go through the Tap's `mxl_sdk` service (`apps/mxl-sdk`, the MXL SDK's GrainWriter and
GrainReader), so this crate does not depend on it. The SDK needs libmxl at run time (`linux/build-mxl-sdk.sh`, or
`WBS_MXL_SO`). Without it the room works over the network alone and the face shows MXL off. MXL is shared memory on
this machine, not a network transmitter: the install profile's refusal stops the network send only.

The packets were written from RFC 8331, ST 12-2 and CEA-708 only. The
[NEOAdvancedTechnology ST 2110-40 Wireshark dissector](https://github.com/NEOAdvancedTechnology/smpte2110-40-dissector)
(GPL) reads them. None of its code is in this repo.

## Files

| File | Job |
|---|---|
| `rust/src/lib.rs` | The shared constants, `GET`/`POST /api/anc`, the devices list and the start |
| `rust/src/generator.rs` | The M5040G generator: its state, SDP, SAP announcement and frame loop |
| `rust/src/receiver.rs` | The M5040R receiver: its state, the join and the read of each packet |
| `rust/src/chat.rs` | The M5040T chat room: the line's UDW, the seats, the repeats, the log, the transcript and the MXL data flows |
| `rust/src/store.rs` | The settings in `anc.json` |
| `rust/wire/` | The wire format, a library that both crates use: the timed record, the CEA-608 pairs, the MXL grain |
| `rust/captions/` | The M5040C: `hear.rs` (audio), `speech_to_text.rs` (its loop), `send.rs` (ANC out and back). It writes down one flow; the intercom has the C303s ([Captioner](https://github.com/WardBeckSystems/C303-Captioner.WBSps.ca)) |
| `rust/speech/` | Speech to text as a library, for the M5040C and each C303: `cut.rs` (phrases), `whisper.rs`, `decoder.rs` (its words, one at a time), `model.rs` (the download), `rows.rs` (caption rows) |
| `rust/wire/` `queue.rs` | What a captioner has to send: timed records and CEA-608, 25 times a second |
| `rust/wire/src/st2110_40.rs` | The RFC 8331 writer and reader (10-bit words, parity, checksum, RTP), ATC and CDP |
| `rust/src/art.rs` | The moving ASCII art of the ART key |
| `rust/src/plugin.rs` | The plugin for the Tap host: the route, the devices and the parameters |
| `rust/build.rs` | Writes the plugin's endpoint catalogue |
| `rust/src/panels.rs` | The ANC receivers of the intercom: eight announcer turrets (`stn1` … `stn8`) and eight panels (`pnl1` … `pnl8`), `GET /api/anc/panels` |
| `rust/src/direct.rs` | The lines that go to one person of the intercom (`say`) |
| `web/index.ts` | The face: the M5040G, M5040R and M5040T modules and their clicks |
| `web/anc.ts` | The face's state: the poll of `GET /api/anc` and the `POST`s |
| `web/captions-face.ts`, `web/captions.ts` | The M5040C module, and its state (the loudness chart reads it too) |
| `web/anc.css` | The face's styles |
| `rust/wire/src/scte104.rs` | The SCTE 104 codec: encode and decode of the `multiple_operation_message` |
| `rust/src/scte.rs` | The SCTE generators, the receiver and the judge (`/api/scte`) |
| `rust/src/scte_listener.rs`, `scte_connection.rs`, `scte_link.rs` | SCTE 104 over TCP: the injector's end, the automation system's end, and what both need of a connection |
| `rust/wire/src/scte104.rs`, `rust/wire/src/scte104/` | The SCTE 104 messages: orders, single operation messages, split messages, the messages of a connection, timestamps |
| `web/scte.ts`, `web/scte.css` | The SCTE bucket: M5041S, M5041T, M5041P, M5041B, M5041R |
| `test/module-test.json` | The checks for `tools/module-test.mjs` (see [TEST.md](TEST.md)) |

The face imports only the XTM shell (`src/app/api-hover`, `src/views/xtm/lib/*`, `src/modules/visible-loop`).

## Test this repository alone

A clone of this repository is enough: the shared crates come from git. On Linux, first install `libasound2-dev libudev-dev pkg-config`.

```sh
cargo test --locked --manifest-path rust/Cargo.toml
cargo test --locked --manifest-path rust/captions/Cargo.toml
cargo test --locked --manifest-path rust/speech/Cargo.toml
cargo test --locked --manifest-path rust/wire/Cargo.toml
```

## Licence

Licensed under the Apache License 2.0 (see LICENSE and NOTICE). © 2016 Tony Kuzub, contributor and maintainer.
