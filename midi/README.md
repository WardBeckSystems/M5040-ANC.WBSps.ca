# MIDI 2.0 profile: ANC.WBSps.ca

Draft, under the development manufacturer identifier 7D. Written by `midi2_profiles.py` of the site building tools; do not edit by hand.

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

Profile `7D 00 00 10 01`. Resources: ResourceList, DeviceInfo, X-State, X-ParameterList, X-Blocks, X-Blocks.

Blocks and connections: [BLOCKS.md](../BLOCKS.md).

The order is that of every control protocol of the Tap: the inputs, then the named parameters, then bare numbered controls.

### Inputs (source connected, signal state, level)

| Parameter | Kind |
|---|---|
| `inputs/anc/adg-N-read-N/source` | text |
| `inputs/anc/adg-N-read-N/state` | enum |
| `inputs/anc/adg-N-read-N/level_db` | number |
| `inputs/anc/anc-pnlN-read-N/source` | text |
| `inputs/anc/anc-pnlN-read-N/state` | enum |
| `inputs/anc/anc-pnlN-read-N/level_db` | number |
| `inputs/anc/anc-stnN-read-N/source` | text |
| `inputs/anc/anc-stnN-read-N/state` | enum |
| `inputs/anc/anc-stnN-read-N/level_db` | number |

### Parameters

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

An input reads `null` when nothing is connected, `connected` when the Tap does not measure it, `silent` or `active` when it does. A level is given only while the state is `active`.

## captions (bucket MXL, 17)

Profile `7D 00 00 11 01`. Resources: ResourceList, DeviceInfo, X-State, X-ParameterList, X-Blocks, X-Blocks.

Blocks and connections: [BLOCKS.md](../BLOCKS.md).

The order is that of every control protocol of the Tap: the inputs, then the named parameters, then bare numbered controls.

### Inputs (source connected, signal state, level)

| Parameter | Kind |
|---|---|
| `inputs/captions/accN-read-N/source` | text |
| `inputs/captions/accN-read-N/state` | enum |
| `inputs/captions/accN-read-N/level_db` | number |

### Parameters

| Parameter | Kind |
|---|---|
| `captions/enable` | bool |
| `captions/send` | bool |
| `captions/src` | text |

An input reads `null` when nothing is connected, `connected` when the Tap does not measure it, `silent` or `active` when it does. A level is given only while the state is `active`.
