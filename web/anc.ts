/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * The state of the ANC (ancillary data) face: the poll of GET /api/anc and the POSTs. The Ward-Beck Audio Tap runs the M5040G generator
 * and the M5040R receiver of SMPTE (Society of Motion Picture and Television Engineers) ST 2110-40 ancillary data (this repository's rust/, /api/anc).
 *
 * The Tap also runs the M5040T ANC chat room (me and five talkers, each line an ST 2110-40 ANC packet, 50 / 02, and
 * each talker's lines also written as an MXL (Media eXchange Layer) data flow).
 *
 * Why a separate file: the state and the network are one job, apart from the HTML (HyperText Markup Language) of the face. Used by index.ts.
 * The poll runs twice a second, only while the rack shows ("lazy off screen").
 */

import { ShownTimer } from '../../src/modules/visible-loop';
import { tapBase } from '../../src/core/tap-base';

/** The address of the local Tap. Why: the Tap serves /api/anc on this port. */
const DAEMON = tapBase();

/** The generator's part of GET /api/anc. Why: the face draws the M5040G from it. */
export interface AncGenerator {
  enable: boolean; name: string; caption: string; song: string; text: string; art: boolean; meters: boolean; art_names: string; cap_now: string; meta_now: string;
  rate: string; tc: boolean; cc: boolean; meta: boolean;
  group: string; port: number; frames: number; timecode: string; error: string; dest: string;
}
/** One DID (Data Identifier) / SDID (Secondary Data Identifier) that the receiver heard. Why: the face lists each one. */
export interface AncDataIdentifier { did: string; sdid: string; name: string; count: number; line: number; age_s: number }
/** The receiver's part of GET /api/anc. Why: the face draws the M5040R from it. */
export interface AncReceiver {
  enable: boolean; src: string; src_name: string; group: string; port: number; fps: number; packets: number; anc: number; pps: number;
  seq_gaps: number; parity_errors: number; checksum_errors: number; truncated: number; not_anc: number; cdp_bad: number;
  from: string; pt: number; age_s: number; timecode: string; caption: string; text: string; error: string; dids: AncDataIdentifier[];
}
/** One talker's seat in the chat room. Why: the face draws one row for each seat. */
export interface ChatSeat {
  src: string; src_name: string; name: string; talker: string; shown: string; group: string; port: number;
  packets: number; lines: number; age_s: number; line_age_s: number; last_line: string; error: string;
  /** '' = empty, 'net' = an ST 2110-40 stream, 'mxl' = an MXL data flow on this machine. */
  kind: '' | 'net' | 'mxl';
  /** The MXL flow that the seat's lines are written to (net), or that it reads (mxl). */
  mxl_flow: string;
  /** The seat's address: '<group>:<port>', 'mxl:<flow id>' or '@own', then '/<sender>' when it keeps one person ('' = empty). */
  addr: string;
  /** The person that the seat keeps (8 hexadecimal digits, '' = anyone), and the sender last heard. */
  sender: string; heard_sender: string;
}
/**
 * One line of the chat transcript (seat 0 = me), from the line's metadata fields: when it was said (`at`, the sender's
 * TIME, and its TC100 `tc`), when it was heard, the sender (8 hexadecimal digits), the name, the text and the sequence.
 * Why: the face's transcript lists them, oldest first.
 */
export interface ChatLine { at: number; tc: string; heard: number; seat: number; sender: string; name: string; text: string; seq: number }
/** The chat room's part of GET /api/anc. Why: the face draws the M5040T from it. */
export interface AncChat {
  enable: boolean; name: string; line: string; group: string; port: number; dest: string; sent: number; error: string;
  /** My ANC address ('<group>:5040/<sender>', what the other people type into a seat) and my sender id. */
  addr: string; sender: string;
  rate: string; refused: string | null; transcript: string; seats: ChatSeat[]; lines: ChatLine[];
  /** MXL: the setting, it writes (the setting and libmxl loaded), libmxl loaded, my flow, grains written, the error. */
  mxl: boolean; mxl_on: boolean; mxl_loaded: boolean; mxl_flow: string; mxl_grains: number; mxl_error: string;
  /** The MXL data flows on this machine, for the seat menu (key "mxl:<flow id>"). */
  mxl_sources: AncSource[];
}
/**
 * A change of one seat: a typed address (`addr`: '<group>[:<port>]', 'mxl:<flow id>', '@own', 'NONE', then
 * '/<sender>'), a pick (`src`: a Discovery key, '@own', 'mxl:<flow id>' or '' = empty), the person it keeps
 * (`sender`, 8 hexadecimal digits, '' = anyone), a label, or a group and port.
 */
export interface ChatSeatChange { addr?: string; src?: string; sender?: string; name?: string; group?: string; port?: number }
/** The `chat` object of POST /api/anc. Why: the face, a script and the tests send it. */
export interface ChatChange { enable?: boolean; name?: string; mxl?: boolean; line?: string; clear?: boolean; seats?: (ChatSeatChange | null)[] }

/** An ST 2110-40 stream that Discovery heard. Why: the SOURCE list shows them. */
export interface AncSource { key: string; name: string; protocol: string }
/** The whole reply of GET /api/anc. Why: the state keeps the last reply. */
export interface Anc { gen: AncGenerator; rx: AncReceiver; chat: AncChat; sources: AncSource[] }

/** The talkers' seats beside mine. Why: the room has me and five talkers. */
export const SEATS = 5;
/** Gives an empty seat. Why: fresh() and a seat that the Tap does not give. */
const emptySeat = (): ChatSeat => ({ src: '', src_name: '', name: '', talker: '', shown: '', group: '', port: 5040, packets: 0, lines: 0, age_s: -1, line_age_s: -1, last_line: '', error: '', kind: '', mxl_flow: '', addr: '', sender: '', heard_sender: '' });

/** Gives an empty reply (all off, no Tap). Why: the face draws this before the first poll and when the Tap is gone. */
export const fresh = (): Anc => ({
  gen: { enable: false, name: '', caption: '', song: '', text: '', art: false, meters: false, art_names: '', cap_now: '', meta_now: '', rate: 'TC100 UTC', tc: true, cc: true, meta: true, group: '', port: 5040, frames: 0, timecode: '', error: '', dest: '' },
  rx: { enable: false, src: '', src_name: '', group: '', port: 5040, fps: 100, packets: 0, anc: 0, pps: 0, seq_gaps: 0, parity_errors: 0, checksum_errors: 0, truncated: 0, not_anc: 0, cdp_bad: 0, from: '', pt: 0, age_s: -1, timecode: '', caption: '', text: '', error: '', dids: [] },
  chat: { enable: false, name: '', line: '', addr: '', sender: '', group: '', port: 5040, dest: '', sent: 0, error: '', rate: 'TC100 UTC', refused: null, mxl: true, mxl_on: false, mxl_loaded: false, mxl_flow: '', mxl_grains: 0, mxl_error: '', mxl_sources: [], transcript: '', seats: Array.from({ length: SEATS }, emptySeat), lines: [] },
  sources: [],
});

/**
 * The last reply of the Tap, the poll and the listeners.
 *
 * Why: the face redraws only when the reply changes, and a click shows at once before the Tap answers.
 */
class AncState {
  reply: Anc = fresh();
  online = false;
  private listeners = new Set<() => void>();
  private shape = '';
  private timer = new ShownTimer(500, () => void this.poll());
  private busy = false;

  /** Adds a listener for a change of the state; gives the function that removes it. Why: the face redraws on a change. */
  onChange(listener: () => void): () => void { this.listeners.add(listener); return () => this.listeners.delete(listener); }
  /** Calls each listener. Why: a new reply or a local change must redraw the face. */
  private emit(): void { this.listeners.forEach((listener) => listener()); }
  /** Polls only while `el` shows. Why: hidden views must not load the Tap ("lazy off screen"). */
  watch(element: Element): void { this.timer.watch(element); }

  /**
   * Gets GET /api/anc. On a failure, it shows NO TAP once.
   *
   * Why: the face must show the live state. A poll that is in progress blocks the next one.
   */
  async poll(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      this.reply = await (await fetch(`${DAEMON}/api/anc`, { cache: 'no-store' })).json();
      // A Tap from before the chat room gives no chat: keep the empty room.
      if (!this.reply.chat) this.reply.chat = fresh().chat;
      this.online = true;
    } catch {
      if (this.online) { this.online = false; this.reply = fresh(); this.shape = ''; this.emit(); }
      return;
    } finally { this.busy = false; }
    const shape = JSON.stringify(this.reply);
    if (shape !== this.shape) { this.shape = shape; this.emit(); }
  }

  /**
   * Sends a change to the generator or the receiver. The face shows the change at once.
   *
   * Why: each key and screen of the face changes the rack through it. The next poll shows the true state.
   */
  set(change: { gen?: Partial<AncGenerator>; rx?: Partial<AncReceiver> & { clear?: boolean }; chat?: ChatChange }): void {
    if (!this.online) return;
    if (change.gen) Object.assign(this.reply.gen, change.gen);
    if (change.rx) Object.assign(this.reply.rx, change.rx);
    if (change.chat?.enable !== undefined) this.reply.chat.enable = change.chat.enable;
    if (change.chat?.name) this.reply.chat.name = change.chat.name;
    if (change.chat?.mxl !== undefined) this.reply.chat.mxl = change.chat.mxl;
    if (change.chat?.line) { this.reply.chat.line = change.chat.line; this.reply.chat.enable = true; }
    this.shape = '';
    this.emit();
    void fetch(`${DAEMON}/api/anc`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(change) })
      .then(async (response) => { if (response.ok) this.reply = await response.json(); })
      .catch(() => {})
      .finally(() => { this.shape = ''; void this.poll(); });
  }
}

/** Says a line in the chat room (it turns the room on). Why: row 1's keyboard and a script say lines through it. */
export const say = (line: string): void => { if (line.trim()) anc.set({ chat: { line } }); };

/**
 * Sets one seat (0-4) and leaves the others: a typed address, a pick from the list, the person it keeps, or a label.
 *
 * Why: the seats array of the POST takes null for each seat that does not change.
 */
export const setSeat = (seatIndex: number, change: ChatSeatChange): void => {
  const seats: (ChatSeatChange | null)[] = Array.from({ length: SEATS }, () => null);
  seats[seatIndex] = change;
  anc.set({ chat: { seats } });
};

/** The one state of the ANC face. Why: index.ts reads it and sends changes through it. */
export const anc = new AncState();
