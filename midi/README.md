# MIDI 2.0 profile: ANC.WBSps.ca

Draft, under the development manufacturer identifier 7D. Written by `tools/midi2_profiles.py`; do not edit by hand.

## Profile messages (universal System Exclusive sub-ID 2)

| Sub-ID | Message |
|---|---|
| `20` | Profile Inquiry |
| `21` | Reply to Profile Inquiry |
| `22` | Set Profile On |
| `23` | Set Profile Off |
| `24` | Profile Enabled Report |
| `25` | Profile Disabled Report |

## anc (bucket MOIP, 16)

Profile `7D 00 00 10 01`. Resources: ResourceList, DeviceInfo, State, X-Blocks.

Blocks and connections: [BLOCKS.md](../BLOCKS.md).

| Parameter | Kind |
|---|---|
| `anc/chat/enable` | bool |
| `anc/chat/line` | text |
| `anc/chat/mxl` | bool |
| `anc/chat/name` | text |
| `anc/gen/art` | bool |
| `anc/gen/caption` | text |
| `anc/gen/enable` | bool |
| `anc/gen/meta` | bool |
| `anc/gen/meters` | bool |
| `anc/gen/text` | text |
| `anc/panel/pnl1/source` | text |
| `anc/panel/pnl2/source` | text |
| `anc/panel/pnl3/source` | text |
| `anc/panel/pnl4/source` | text |
| `anc/panel/pnl5/source` | text |
| `anc/panel/pnl6/source` | text |
| `anc/panel/pnl7/source` | text |
| `anc/panel/pnl8/source` | text |
| `anc/panel/stn1/source` | text |
| `anc/panel/stn2/source` | text |
| `anc/panel/stn3/source` | text |
| `anc/panel/stn4/source` | text |
| `anc/panel/stn5/source` | text |
| `anc/panel/stn6/source` | text |
| `anc/panel/stn7/source` | text |
| `anc/panel/stn8/source` | text |
| `anc/rx/enable` | bool |
| `anc/rx/src` | text |

## captions (bucket MXL, 17)

Profile `7D 00 00 11 01`. Resources: ResourceList, DeviceInfo, State, X-Blocks.

Blocks and connections: [BLOCKS.md](../BLOCKS.md).

| Parameter | Kind |
|---|---|
| `captions/enable` | bool |
| `captions/send` | bool |
| `captions/src` | text |
