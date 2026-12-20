/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * The face of the ANC (ancillary data) rack (MOIP (Media over Internet Protocol) → ANC): the M5040G generator and the M5040R receiver, and their clicks.
 *
 * The user asked for it (user, 2026-12-11: "an AnC data receiver module … and an anc data generator that
 * generates a meta data payload over SMPTE (Society of Motion Picture and Television Engineers) ST 2110-40 payloads … make two new modules").
 *
 * M5040G, the generator:
 * - SEND: sends one ST 2110-40 packet each frame (lit: it sends). Discovery announces it over SAP (Session Announcement Protocol).
 * - TC, CC, META, METERS, ART: what it carries: ATC (Ancillary Time Code) timecode, CEA-608 captions, the metadata. METERS puts the L and R
 *   of the main meters in place of the caption and the metadata (user, 2026-12-12: "that should be a button called
 *   meters"). ART puts random moving ASCII (American Standard Code for Information Interchange) art there (user, 2026-12-12: "a bunch of randome moving asci art as well").
 * - TC100 UTC (Coordinated Universal Time): the timecode. It is always the TCG's (Timecode Generator; user, 2026-12-11: "this should always be the UTC 100 from the tcg").
 * - CAPTION, METADATA: what goes out. Click (tap) one to type into a box in its place (user, 2026-12-12: "in the
 *   caption and meta data I would like to be able to type into a box"). ENTER or a click elsewhere keeps the text.
 *   Escape keeps the old text. An empty METADATA sends the song that plays (user, 2026-12-11).
 *
 * M5040R, the receiver:
 * - SOURCE: the stream that it takes: an ST 2110-40 stream that Discovery heard, or this Tap's own M5040G. A click
 *   shows the list.
 * - RECEIVE: joins the stream. The lamp is green while packets come, and red on errors.
 * - TIMECODE, CAPTION, METADATA: what came.
 * - DID (Data Identifier) SDID (Secondary Data Identifier): each DID / SDID that came, with its count. Its lamp is lit while it comes.
 * - `SEQ`, `PAR`, `SUM` (the lamps): sequence gaps, parity errors and checksum errors.
 *
 * M5040T, the ANC chat room (ANC.WBSps.ca#1): me and five talkers, other people (owner, 2026-12-14: "each seat is set
 * by an ANC address, or by a pointer to a flow to read, and shows that person's lines"; "every line is typed"; a line
 * goes on the wire as ANC metadata, its SENDER, SEQUENCE, TIME, NAME and TEXT fields).
 * - CHAT: the room on (lit: it sends my presence and listens on the seats). Saying a line turns it on.
 * - MXL (Media eXchange Layer): each talker's lines also written as an MXL data flow (video/smpte291): mine and each network seat's. Its
 *   lamp is green while it writes, and dark when libmxl is not loaded (the room then works over the network alone).
 * - SEAT: a setting ring (BACK / NEXT, a click on its screen gives the list): ME, then SEAT 2 … 6. It picks the row
 *   that ADDRESS shows. A click on a row picks it too; the picked row glows.
 * - ADDRESS: the picked seat's address on a red screen: '<group>:<port>' (an ANC address) or 'MXL:<flow id>' (a
 *   pointer to a flow), and on the second row the person it keeps ('/<sender>', else ANY TALKER). A click opens the
 *   dot keyboard to type it; ENTER sets the seat, an empty address or NONE empties it. On ME it shows my own address
 *   in green, the one to give the other people.
 * - Row 1 (me): my name on yellow, my last line. A click on the line opens the dot keyboard to type a line; ENTER
 *   says it at once. A click on the name opens the keyboard to rename me.
 * - Rows 2-6 (the talkers): each talker's name on yellow, a lamp (lit when a line came in the last few seconds) and
 *   the last line. A click on the name types the seat's label. A click on the row gives the list: NONE, TYPE AN
 *   ADDRESS, THIS TAP, an ST 2110-40 stream that Discovery heard, an MXL data flow on this machine.
 * - Under the rows: the transcript, oldest first: each line's time (the sender's TIME, as TC100 UTC), who and what.
 *   The Tap logs every line.
 */

import { registerApiHover, type ApiTarget } from '../../src/app/api-hover';
import { dotName, dotRow, twoLines } from '../../src/views/xtm/lib/dot-name';
import { openDotMenu, dotMenuOpenFrom, closeDotMenu, type DotChoice } from '../../src/views/xtm/lib/dot-select';
import { openDotKeyboard } from '../../src/views/xtm/lib/dot-keyboard';
import { stepHtml, paintStep, stepScreenClick, type StepOpt } from '../../src/views/xtm/lib/dot-step';
import { patchRack } from '../../src/modules/rack-patch';
import { racks } from '../../src/audio/engine/racks';
import { captionsHtml, captionsClick, captionsApi, captionsTick, captionsRows } from './captions-face';
import { captions } from './captions';
import { anc, say, setSeat, SEATS, type ChatSeat } from './anc';

/** Escapes text for HTML (HyperText Markup Language). Why: names and captions come from the network. */
const escapeHtml = (value: unknown): string =>
  String(value ?? '').replace(/[&<>"]/g, (character) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[character]!));
/** The characters in a screen row. Why: the screens and art.rs use 16 columns. */
const SCREEN_COLUMNS = 16;
/** Gives a caption or the metadata as two rows of the screen. Why: both screens show two rows. */
const two = (text: string): string => `<span class="anc-two">${rows(text).map((row) => (art(text) ? dotRow(row, SCREEN_COLUMNS, 'yellow') : dotName(row || ' ', SCREEN_COLUMNS, '', 'yellow'))).join('')}</span>`;
/** Tells if the text is an ART frame: two rows of 16 together, with spaces in the picture (art.rs). Why: art must not wrap at spaces. */
const art = (text: string): boolean => text.length === 2 * SCREEN_COLUMNS && /\s{2}/.test(text);
/** Gives the two rows of a text: an ART frame cut at 16, else the text wrapped at words. Why: two() draws these rows. */
const rows = (text: string): [string, string] => (art(text) ? [text.slice(0, SCREEN_COLUMNS), text.slice(SCREEN_COLUMNS)] : twoLines(text, SCREEN_COLUMNS));
/** The screens that take typed text: the field, its limit, the text when empty. Why: type() makes the box from it. */
const TYPED = { caption: { max: 32, empty: 'NONE' }, text: { max: 255, empty: 'THE SONG' } } as const;
/** A field that takes typed text. */
type Typed = keyof typeof TYPED;
/** The value of this Tap's own generator in the SOURCE list. Why: it has no Discovery key. */
const OWN = '@own';
/** The value of TYPE AN ADDRESS in a seat's list. Why: it opens the keyboard instead of setting a source. */
const TYPE = '#type';
/** The characters of a name on the room's yellow labels. Why: a user label is 8 characters (yellow-user-labels). */
const NAME_COLUMNS = 8;
/** The characters of a line on a room row. */
const LINE_COLUMNS = 20;
/** The characters that the keyboard takes for a line: two rows of the transcript. */
const LINE_MAXIMUM = 40;
/** The seconds that a seat's lamp stays lit after a line. */
const LIT_SECONDS = 5;
/** The transcript lines that the face shows. */
const LOG_ROWS = 12;
/** The characters of an address on the keyboard: an MXL flow id (36) with 'MXL:' and '/<sender>'. */
const ADDRESS_MAXIMUM = 52;
/** The characters of a row of the ADDRESS screen: an ANC address with its port, or most of an MXL flow id. */
const ADDRESS_COLUMNS = 24;
/** The row of the room that SEAT and ADDRESS show: 0 = me, 1-5 = the talkers' seats. Why: the face's own choice, not the Tap's. */
let picked = 0;

/** Gives the HTML of a latching key. Why: each key of both modules has the same markup. */
function key(on: boolean, data: string, label: string, title: string, disabled = false): string {
  return `<button type="button" class="wbs-key${on ? ' active' : ''}" ${data} aria-pressed="${on}" title="${escapeHtml(title)}"${disabled ? ' disabled' : ''}>${label}</button>`;
}

/** Gives the HTML of the M5040G. Why: render() draws it from the last reply. */
function generatorHtml(): string {
  const generator = anc.reply.gen, on = anc.online;
  const idle = on ? '' : ' ir-idle';
  const live = on && generator.enable && !generator.error;
  const tc = !on ? 'NO TAP' : generator.enable && generator.tc ? generator.timecode || '--:--:--:--' : 'OFF';
  return `<section class="wbs-mod ir-mod anc-mod anc-gen" data-rack-units="2" style="--rack-units:2" aria-label="M5040G ANC generator">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5040G</span></div>
    <div class="wbs-mod-does">ANC GENERATOR</div>
    <div class="wbs-mod-grp${idle}">
      <div class="anc-row"><i class="anc-lamp${live ? ' lit' : generator.error ? ' bad' : ''}" title="${escapeHtml(generator.error || (live ? `sending to ${generator.dest}` : 'not sending'))}"></i>
        ${key(generator.enable, 'data-anc-gen="enable"', 'SEND', generator.enable ? `Sending ST 2110-40 to ${generator.dest}, ${generator.frames} frames: press to stop` : 'Send ST 2110-40 ancillary data, one packet a frame, announced over SAP')}</div>
    </div>
    <div class="wbs-mod-grp${idle}"><div class="wbs-keys" style="--wbs-keys:5">
      ${key(generator.tc, 'data-anc-gen="tc"', 'TC', 'ATC timecode (ST 12-2, DID 60 / 60, line 9)')}
      ${key(generator.cc, 'data-anc-gen="cc"', 'CC', 'CEA-608 captions in a CEA-708 CDP (DID 61 / 01, line 10)')}
      ${key(generator.meta, 'data-anc-gen="meta"', 'META', 'The metadata: as typed, else the song playing (DID 50 / 01, line 11)')}
      ${key(generator.meters, 'data-anc-gen="meters"', 'METERS', generator.meters ? 'The L and R of the main meters in place of the caption and the metadata: press for the typed ones' : 'The L and R of the main meters (3 dB a block, −42…0 dBFS) in place of the caption and the metadata')}
      ${key(generator.art, 'data-anc-gen="art"', 'ART', generator.art ? 'Dancing ASCII in place of the caption and the metadata: press for the typed ones' : 'A string of dancing ASCII that moves around, in place of the caption and the metadata')}
    </div></div>
    <div class="wbs-mod-grp${idle}" data-title="TC100 UTC" title="TC100 UTC, the TCG's: ATC (DID 60 / 60, line 9), 100 packets a second">${dotName(tc, SCREEN_COLUMNS, '', live && generator.tc ? 'green' : 'red')}</div>
    <div class="wbs-mod-grp${idle}" data-title="CAPTION">
      <span class="anc-screen" data-anc-edit="caption" role="button" tabindex="0" title="${escapeHtml(`${generator.caption || 'No caption'}: click to type the caption`)}">${two((generator.art || generator.meters) && generator.cap_now ? generator.cap_now : generator.caption || 'NONE')}</span>
    </div>
    <div class="wbs-mod-grp${idle}" data-title="METADATA">
      <span class="anc-screen" data-anc-edit="text" role="button" tabindex="0" title="${escapeHtml(generator.text ? `${generator.text}: click to type the metadata` : generator.song ? `${generator.song}: the song playing, sent as metadata; click to type your own` : 'No song playing: click to type the metadata')}">${two((generator.art || generator.meters) && generator.meta_now ? generator.meta_now : generator.text || generator.song || 'NO SONG')}</span>
    </div>
  </section>`;
}

/** Gives the HTML of the M5040R. Why: render() draws it from the last reply. */
function receiverHtml(): string {
  const receiver = anc.reply.rx, on = anc.online;
  const idle = on ? '' : ' ir-idle';
  const coming = on && receiver.enable && receiver.age_s >= 0 && receiver.age_s < 1.5;
  const errors = receiver.seq_gaps + receiver.parity_errors + receiver.checksum_errors + receiver.truncated + receiver.cdp_bad;
  const sourceName = !on ? 'NO TAP' : receiver.src ? receiver.src_name || receiver.src : isOwn() ? 'M5040G' : receiver.group ? `${receiver.group}` : 'NO SOURCE';
  const lampTitle = !receiver.enable ? 'not receiving' : coming ? `${receiver.pps} packets a second from ${receiver.from} (PT ${receiver.pt})${errors ? `, ${errors} errors` : ''}` : receiver.error || `nothing from ${receiver.group}:${receiver.port}`;
  const dids = receiver.dids.map((identifier) => {
    const lit = identifier.age_s >= 0 && identifier.age_s < 1.5;
    return `<div class="anc-did" title="${escapeHtml(`DID ${identifier.did} SDID ${identifier.sdid}: ${identifier.name}, line ${identifier.line}, ${identifier.count} packets`)}"><i class="anc-lamp${lit ? ' lit' : ''}"></i>${dotName(`${identifier.did.slice(2)}${identifier.sdid.slice(2)} ${identifier.name}`, SCREEN_COLUMNS, '', lit ? 'green' : 'red')}</div>`;
  }).join('');
  const errorLamp = (errorCount: number, label: string, title: string) => `<span class="anc-err${errorCount ? ' bad' : ''}" title="${escapeHtml(`${title}: ${errorCount}`)}"><i class="anc-lamp${errorCount ? ' bad' : ''}"></i>${label}</span>`;
  return `<section class="wbs-mod ir-mod anc-mod anc-rx" data-rack-units="2" style="--rack-units:2" aria-label="M5040R ANC receiver">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5040R</span></div>
    <div class="wbs-mod-does">ANC RECEIVER</div>
    <div class="wbs-mod-grp${idle}" data-title="SOURCE">
      <span class="anc-screen" data-anc-src role="button" tabindex="0" title="${escapeHtml(`${sourceName} (${receiver.group}:${receiver.port}): click to pick an ST 2110-40 stream`)}">${dotName(sourceName, SCREEN_COLUMNS, '', coming ? 'green' : 'red')}</span>
    </div>
    <div class="wbs-mod-grp${idle}">
      <div class="anc-row"><i class="anc-lamp${coming ? (errors ? ' bad' : ' lit') : ''}" title="${escapeHtml(lampTitle)}"></i>
        ${key(receiver.enable, 'data-anc-rx="enable"', 'RECEIVE', receiver.enable ? 'Receiving: press to leave the stream' : 'Join the stream and read its ancillary data')}</div>
    </div>
    <div class="wbs-mod-grp${idle}" data-title="TIMECODE">${dotName(receiver.timecode || '--:--:--:--', SCREEN_COLUMNS, '', coming && receiver.timecode ? 'green' : 'red')}</div>
    <div class="wbs-mod-grp${idle}" data-title="CAPTION">${two(receiver.caption)}</div>
    <div class="wbs-mod-grp${idle}" data-title="METADATA">${two(receiver.text)}</div>
    <div class="wbs-mod-grp anc-dids${idle}" data-title="DID SDID">${dids || dotName('NONE', SCREEN_COLUMNS, '', 'red')}</div>
    <div class="wbs-mod-grp${idle}" data-title="ERRORS"><div class="anc-errs" data-anc-clear role="button" tabindex="0" title="Sequence gaps, parity and checksum errors: click to clear">
      ${errorLamp(receiver.seq_gaps, 'SEQ', 'RTP sequence gaps')}${errorLamp(receiver.parity_errors, 'PAR', 'parity errors (10-bit words)')}${errorLamp(receiver.checksum_errors + receiver.cdp_bad + receiver.truncated, 'SUM', 'checksum errors, bad CDPs, short payloads')}
    </div></div>
  </section>`;
}

/** Gives one row of the room: the lamp, the yellow name and the last line. The picked row glows. Why: chatHtml() draws six of them. */
function seatRow(rowIndex: number, name: string, line: string, lit: boolean, live: boolean, title: string): string {
  const me = rowIndex === 0;
  const nameAttributes = me ? ' data-anc-me="name" role="button" tabindex="0" title="My name: click to rename"' : ` data-anc-seat-name="${rowIndex - 1}" role="button" tabindex="0" title="Seat ${rowIndex + 1}'s label: click to type it"`;
  return `<div class="anc-seat${me ? ' anc-me' : ''}${rowIndex === picked ? ' anc-picked' : ''}" ${me ? 'data-anc-pick="0"' : `data-anc-seat="${rowIndex - 1}" role="button" tabindex="0"`} title="${escapeHtml(title)}">
    <i class="anc-lamp anc-seat-lamp${lit ? ' lit' : ''}"></i>
    <span class="anc-screen anc-seat-name"${nameAttributes}>${dotName(name || (me ? 'ME' : '—'), NAME_COLUMNS, '', 'yellow')}</span>
    <span class="anc-screen anc-seat-line"${me ? ' data-anc-me="line" role="button" tabindex="0" title="Click to type a line"' : ''}>${dotName(line || ' ', LINE_COLUMNS, '', lit || (me && live) ? 'green' : 'red')}</span>
  </div>`;
}

/** Gives the two rows of an address: the place (group:port, MXL:<flow id>, THIS TAP) and the person ('/<sender>' → ANY TALKER when none). */
function addressRows(address: string): [string, string] {
  if (!address) return ['NONE', ''];
  const match = /^(.*)\/([0-9A-Fa-f]{1,8})$/.exec(address);
  const [base, who] = match ? [match[1]!, match[2]!.toUpperCase().padStart(8, '0')] : [address, ''];
  const place = base === OWN ? 'THIS TAP' : base.replace(/^mxl:/i, 'MXL:').toUpperCase();
  return [place, who ? `/${who}` : 'ANY TALKER'];
}

/** The SEAT ring's states: ME, then SEAT 2 … 6 with each seat's name on the second row. Why: paintStep and the list read it. */
function seatOptions(): StepOpt[] {
  const chat = anc.reply.chat;
  return [
    ['0', 'ME', `Me, ${chat.name}: my address ${chat.addr}`, ['ME', chat.name.slice(0, 8)]],
    ...chat.seats.map((seat, seatIndex): StepOpt => [String(seatIndex + 1), `SEAT ${seatIndex + 2}`, seat.addr ? `${seat.shown || 'TALKER'} · ${seat.addr}` : 'empty', [`SEAT ${seatIndex + 2}`, (seat.kind ? seat.shown || 'TALKER' : 'EMPTY').slice(0, 8)]]),
  ];
}

/** Gives the HTML of the M5040T. Why: render() draws it from the last reply. */
function chatHtml(): string {
  const chat = anc.reply.chat, on = anc.online;
  const idle = on ? '' : ' ir-idle';
  const live = on && chat.enable && !chat.error && !chat.refused;
  const meLit = live && chat.lines.some((line) => line.seat === 0 && Date.now() / 1000 - line.at < LIT_SECONDS);
  const where = (seat: ChatSeat) => seat.kind === 'mxl' ? `MXL ${seat.mxl_flow || seat.src.slice(4)}` : `${seat.group}:${seat.port}${seat.mxl_flow ? `, written to MXL ${seat.mxl_flow}` : ''}`;
  const seatTitle = (seat: ChatSeat, seatIndex: number) => !seat.kind ? `Seat ${seatIndex + 2}: empty, click to set it by an address or a pick`
    : `${seat.shown || seat.src_name || seat.group} (${seat.addr}; ${where(seat)}), ${seat.lines} lines${seat.error ? `, ${seat.error}` : ''}: click to set another talker`;
  const rows = [
    seatRow(0, on ? chat.name : 'NO TAP', chat.line, meLit, live, `Me, ${chat.name}: my address ${chat.addr || '-'}, sending to ${chat.dest || 'the room'}`),
    ...chat.seats.map((seat, seatIndex) => seatRow(seatIndex + 1, seat.kind ? seat.shown || 'TALKER' : '', seat.last_line, chat.enable && seat.line_age_s >= 0 && seat.line_age_s < LIT_SECONDS, live, seatTitle(seat, seatIndex))),
  ].join('');
  // Oldest first, each line with its time (the sender's TIME as TC100 UTC, to the second) and its sender.
  const log = chat.lines.slice(-LOG_ROWS).map((line) => {
    const who = (line.name || '?').slice(0, NAME_COLUMNS);
    const ink = line.seat === 0 ? 'green' : 'red';
    return `<div class="anc-log-row" title="${escapeHtml(`${line.tc} UTC, ${line.name} (sender ${line.sender}, line ${line.seq}): ${line.text}`)}">${dotName(line.tc.slice(0, 8), 8, '', ink)}${dotName(`${who}:${line.text}`, NAME_COLUMNS + LINE_COLUMNS, '', ink)}</div>`;
  }).join('');
  // ADDRESS: the picked seat's address, or mine (green) on ME.
  const pickedSeat = picked > 0 ? chat.seats[picked - 1] : undefined;
  const [addressFirstRow, addressSecondRow] = picked === 0 ? addressRows(on ? chat.addr : '') : addressRows(pickedSeat?.addr ?? '');
  const addressInk = picked === 0 ? (live ? 'green' : 'red') : pickedSeat?.kind && pickedSeat.line_age_s >= 0 && pickedSeat.line_age_s < LIT_SECONDS ? 'green' : 'red';
  const addressTitle = picked === 0 ? `My ANC address, ${chat.addr}: give it to the other people, to type into one of their seats`
    : `Seat ${picked + 1}'s address${pickedSeat?.addr ? `, ${pickedSeat.addr}` : ': none'}: click to type an ANC address (group:port) or a flow (MXL:<flow id>), then /<sender> to keep one person`;
  const why = chat.refused ? chat.refused : chat.error;
  const mxlTitle = !chat.mxl_loaded ? `MXL: no libmxl in this Tap${chat.mxl_error ? ` (${chat.mxl_error})` : ''}, the room works over the network alone`
    : chat.mxl_error ? `MXL: ${chat.mxl_error}` : chat.mxl_on ? `Writing each talker's lines as MXL data flows${chat.mxl_flow ? `, mine ${chat.mxl_flow}` : ''}, ${chat.mxl_grains} grains: press to stop` : 'Write each talker\'s lines as MXL data flows (video/smpte291)';
  return `<section class="wbs-mod ir-mod anc-mod anc-chat" data-rack-units="3" style="--rack-units:3" aria-label="M5040T ANC chat room">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5040T</span></div>
    <div class="wbs-mod-does">ANC CHAT</div>
    <div class="wbs-mod-grp${idle}">
      <div class="anc-row"><i class="anc-lamp${live ? ' lit' : why ? ' bad' : ''}" title="${escapeHtml(why || (live ? `in the room: ${chat.sent} packets sent to ${chat.dest}` : 'out of the room'))}"></i>
        ${key(chat.enable, 'data-anc-chat="enable"', 'CHAT', chat.enable ? 'In the room: press to leave' : 'Join the room: send my presence and listen to the five seats')}</div>
      <div class="anc-row"><i class="anc-lamp${chat.mxl_on && chat.enable && !chat.mxl_error ? ' lit' : chat.mxl && chat.mxl_error ? ' bad' : ''}" title="${escapeHtml(mxlTitle)}"></i>
        ${key(chat.mxl_on, 'data-anc-chat="mxl"', 'MXL', mxlTitle, on && !chat.mxl_loaded)}</div>
    </div>
    <div class="anc-seat-set${idle}">${stepHtml('SEAT', 'anc-seat', 'M5040T seat')}
      <div class="wbs-mod-grp" data-title="ADDRESS">
        <span class="anc-screen anc-two" ${picked === 0 ? '' : 'data-anc-addr role="button" tabindex="0" '}title="${escapeHtml(addressTitle)}">${dotName(addressFirstRow, ADDRESS_COLUMNS, '', addressInk)}${dotName(addressSecondRow || ' ', ADDRESS_COLUMNS, '', addressInk)}</span>
      </div>
    </div>
    <div class="wbs-mod-grp anc-seats${idle}" data-title="ROOM">${rows}</div>
    <div class="wbs-mod-grp anc-log${idle}" data-title="TRANSCRIPT">${log || dotName('NO LINES', NAME_COLUMNS + LINE_COLUMNS, '', 'red')}</div>
  </section>`;
}

/** Tells if the receiver takes this Tap's own generator. Why: SOURCE then shows M5040G, not a group. */
function isOwn(): boolean {
  const { gen: generator, rx: receiver } = anc.reply;
  return !receiver.src && ((receiver.group === generator.group && receiver.port === generator.port) || (receiver.group === '127.0.0.1' && receiver.port === generator.port));
}

/**
 * The ANC rack in the XTM (Ward-Beck XTM console): draws the two modules and handles their clicks.
 *
 * Why: the XTM mounts it on MOIP → ANC.
 */
export class AncView {
  constructor(private host: HTMLElement) {}

  /** Starts the poll, draws the rack and adds the click, key and API (Application Programming Interface) hover handlers. Why: the XTM calls it once. */
  build(): this {
    anc.onChange(() => this.render());
    anc.watch(this.host);
    captions.onChange(() => { captionsTick(this.host); this.render(); });
    captions.watch(this.host);
    racks.watch(this.host); // The flows for the M5040C's INPUT.
    this.render();
    this.host.addEventListener('click', (clickEvent) => this.click(clickEvent));
    this.host.addEventListener('keydown', (keyEvent) => { if ((keyEvent.key === 'Enter' || keyEvent.key === ' ') && (keyEvent.target as HTMLElement).matches('[role="button"]')) this.click(keyEvent); });
    registerApiHover((element) => this.apiOf(element));
    return this;
  }

  /**
   * Draws the rack: only what changed (patchRack), so the modules keep still (user, 2026-12-14: "this jiggles").
   * It waits while a menu, a keyboard or a typed box is open. Why: a redraw must not close them.
   */
  private render(): void {
    if (document.querySelector('.dm-menu, .dm-kbd') || this.host.querySelector('.anc-type')) return;
    captionsRows(this.host);
    if (!patchRack(this.host, `<div class="wbs-bay ir-bay anc-bay">${generatorHtml()}${receiverHtml()}${chatHtml()}${captionsHtml()}</div>`)) return;
    captionsRows(this.host); // A module that was made new has an empty list.
    const ring = this.host.querySelector('.anc-chat .dm-step');
    if (ring) paintStep(ring, seatOptions(), String(picked), (value) => ({ 'anc-pick': value }), picked === 0 ? anc.online && anc.reply.chat.enable : !!anc.reply.chat.seats[picked - 1]?.kind);
    const talk = this.host.querySelector<HTMLElement>('.anc-chat .anc-log');
    if (talk) talk.scrollTop = talk.scrollHeight;
  }

  /** Handles a click or a key on a key, a screen or SOURCE. Why: each control of the face acts through it. */
  private click(clickEvent: Event): void {
    if (captionsClick(clickEvent, () => this.render())) return;
    if (!anc.online) return;
    const target = clickEvent.target as HTMLElement;
    const generator = anc.reply.gen;
    if (target.closest('.anc-type')) return;
    // SEAT: the ring's screen gives the list; BACK, NEXT and a pick go through data-anc-pick.
    if (stepScreenClick(clickEvent, () => seatOptions(), (_group, value) => ({ 'anc-pick': value }))) return;
    const pick = target.closest<HTMLElement>('[data-anc-pick]');
    if (pick && !target.closest('[data-anc-me]')) { picked = +pick.dataset.ancPick!; this.render(); return; }
    if (target.closest('[data-anc-addr]') && picked > 0) { this.typeAddress(picked - 1); return; }
    const label = target.closest<HTMLElement>('[data-anc-seat-name]');
    if (label) {
      const seatIndex = +label.dataset.ancSeatName!;
      picked = seatIndex + 1;
      openDotKeyboard({ title: `SEAT ${seatIndex + 2} NAME`, value: anc.reply.chat.seats[seatIndex]?.name ?? '', max: NAME_COLUMNS * 2, done: (name) => setSeat(seatIndex, { name }) });
      return;
    }
    const generatorKey = target.closest<HTMLElement>('[data-anc-gen]')?.dataset.ancGen as 'enable' | 'tc' | 'cc' | 'meta' | 'meters' | 'art' | undefined;
    if (generatorKey) { anc.set({ gen: { [generatorKey]: !generator[generatorKey] } }); return; }
    if (target.closest('[data-anc-rx="enable"]')) { anc.set({ rx: { enable: !anc.reply.rx.enable } }); return; }
    if (target.closest('[data-anc-clear]')) { anc.set({ rx: { clear: true } }); return; }
    if (target.closest('[data-anc-chat="enable"]')) { anc.set({ chat: { enable: !anc.reply.chat.enable } }); return; }
    if (target.closest('[data-anc-chat="mxl"]')) { anc.set({ chat: { mxl: !anc.reply.chat.mxl } }); return; }
    const me = target.closest<HTMLElement>('[data-anc-me]')?.dataset.ancMe;
    if (me === 'line') {
      openDotKeyboard({ title: 'SAY', value: '', max: LINE_MAXIMUM, done: (line) => say(line) });
      return;
    }
    if (me === 'name') {
      openDotKeyboard({ title: 'MY NAME', value: anc.reply.chat.name, max: NAME_COLUMNS * 2, done: (name) => { if (name) anc.set({ chat: { name } }); else this.render(); } });
      return;
    }
    const seat = target.closest<HTMLElement>('[data-anc-seat]');
    if (seat) {
      clickEvent.preventDefault();
      if (dotMenuOpenFrom(seat)) { closeDotMenu(); return; }
      const seatIndex = +seat.dataset.ancSeat!;
      const seatState = anc.reply.chat.seats[seatIndex];
      if (picked !== seatIndex + 1) { picked = seatIndex + 1; this.render(); }
      const row = this.host.querySelector<HTMLElement>(`[data-anc-seat="${seatIndex}"]`) ?? seat;
      const choices: DotChoice[] = [
        { value: '', label: 'NONE', title: 'An empty seat' },
        { value: TYPE, label: 'TYPE AN ADDRESS', title: 'Type an ANC address (group:port) or a flow (MXL:<flow id>) on the dot keyboard, then /<sender> to keep one person' },
        { value: OWN, label: 'THIS TAP', title: 'This Tap\'s own room: a test on one box' },
        ...anc.reply.sources.map((source) => ({ value: source.key, label: source.name, title: `${source.protocol} · ${source.key}` })),
        ...(anc.reply.chat.mxl_sources ?? []).map((flow) => ({ value: flow.key, label: `MXL ${flow.name}`, title: `An MXL data flow on this machine · ${flow.key.slice(4)}` })),
      ];
      openDotMenu(row, choices, seatState?.src ?? '', (value) => { if (value === TYPE) this.typeAddress(seatIndex); else setSeat(seatIndex, { src: value }); }, undefined, `M5040T seat ${seatIndex + 2}`);
      return;
    }
    const edit = target.closest<HTMLElement>('[data-anc-edit]');
    if (edit) { this.type(edit, edit.dataset.ancEdit as Typed); return; }
    const sourceScreen = target.closest<HTMLElement>('[data-anc-src]');
    if (sourceScreen) {
      clickEvent.preventDefault();
      if (dotMenuOpenFrom(sourceScreen)) { closeDotMenu(); return; }
      const receiver = anc.reply.rx;
      const choices: DotChoice[] = [
        { value: OWN, label: 'M5040G (THIS TAP)', title: `${generator.group}:${generator.port}` },
        ...anc.reply.sources.map((source) => ({ value: source.key, label: source.name, title: `${source.protocol} · ${source.key}` })),
      ];
      openDotMenu(sourceScreen, choices, receiver.src || (isOwn() ? OWN : ''), (value) => {
        if (value === OWN) anc.set({ rx: { group: generator.group, port: generator.port, enable: true } });
        else anc.set({ rx: { src: value, enable: true } });
      }, undefined, 'M5040R source');
    }
  }

  /**
   * Opens the dot keyboard on seat `i`'s address; ENTER sets the seat by it (empty or NONE: an empty seat).
   *
   * Why: the owner (2026-12-14): each seat is set by an ANC address or a pointer to a flow to read.
   */
  private typeAddress(seatIndex: number): void {
    const seat = anc.reply.chat.seats[seatIndex];
    const others = anc.reply.chat.seats.map((other) => other.addr.toUpperCase()).filter(Boolean);
    openDotKeyboard({ title: `SEAT ${seatIndex + 2} ADDRESS`, value: seat?.addr ?? '', max: ADDRESS_MAXIMUM, words: others, done: (typed) => setSeat(seatIndex, { addr: typed || 'NONE' }) });
  }

  /**
   * Puts a box to type in, in the place of the screen. On a touch screen, the on-screen keyboard comes up.
   * ENTER or a click elsewhere keeps the text.
   *
   * Why: the user asked to type the caption and the metadata into a box (user, 2026-12-12).
   */
  private type(screen: HTMLElement, field: Typed): void {
    const box = document.createElement('input');
    box.type = 'text';
    box.className = 'anc-type';
    box.maxLength = TYPED[field].max;
    box.value = anc.reply.gen[field] ?? '';
    box.placeholder = TYPED[field].empty;
    box.spellcheck = false;
    box.autocomplete = 'off';
    box.setAttribute('enterkeyhint', 'done');
    box.setAttribute('aria-label', field === 'caption' ? 'M5040G caption' : 'M5040G metadata (empty: the song)');
    let done = false;
    const finish = (keep: boolean) => {
      if (done) return;
      done = true;
      const value = box.value;
      box.replaceWith(screen); // patchRack writes into the screen that was there.
      if (keep && value !== (anc.reply.gen[field] ?? '')) anc.set({ gen: { [field]: value } }); else this.render();
    };
    box.addEventListener('keydown', (keyEvent) => {
      keyEvent.stopPropagation();
      if (keyEvent.key === 'Enter') finish(true);
      else if (keyEvent.key === 'Escape') finish(false);
    });
    box.addEventListener('blur', () => finish(true));
    screen.replaceWith(box);
    box.focus();
    box.select();
  }

  /** Gives the API call of the control under the pointer, or null. Why: the API hover shows it (src/app/api-hover). */
  private apiOf(element: Element): ApiTarget | null {
    if (!this.host.contains(element)) return null;
    const hovered = element as HTMLElement;
    const captionsTarget = captionsApi(hovered);
    if (captionsTarget) return captionsTarget;
    const generator = anc.reply.gen, receiver = anc.reply.rx;
    const generatorModule = 'M5040G ANC generator', receiverModule = 'M5040R ANC receiver';
    const generatorDoes = 'SMPTE ST 2110-40 ancillary data out: TC100 UTC timecode (the TCG\'s), CEA-608 captions, metadata (typed, else the song), moving ASCII art';
    const receiverDoes = 'SMPTE ST 2110-40 ancillary data in: what each DID / SDID carries, and its errors';
    const chat = anc.reply.chat;
    const chatModule = 'M5040T ANC chat room', chatDoes = 'Me and five talkers: each typed line an ST 2110-40 ANC packet (DID 50 / SDID 02) of metadata fields (SENDER, SEQ, TIME, NAME, TEXT), and an MXL data flow grain (video/smpte291), every line logged';
    if (hovered.dataset?.ancChat === 'enable') return { module: chatModule, does: chatDoes, control: 'CHAT', value: String(chat.enable), range: 'true | false', method: 'POST', path: '/api/anc', body: { chat: { enable: !chat.enable } }, read: '/api/anc → .chat.enable' };
    if (hovered.dataset?.ancChat === 'mxl') return { module: chatModule, does: chatDoes, control: 'MXL', value: String(chat.mxl), range: 'true | false', method: 'POST', path: '/api/anc', body: { chat: { mxl: !chat.mxl } }, read: '/api/anc → .chat.mxl_on' };
    if (hovered.dataset?.ancMe === 'line') return { module: chatModule, does: chatDoes, control: 'SAY', value: chat.line, range: 'UTF-8, up to 255 bytes with my name', method: 'POST', path: '/api/anc', body: { chat: { line: '<text>' } }, read: '/api/anc → .chat.lines' };
    if (hovered.dataset?.ancMe === 'name') return { module: chatModule, does: chatDoes, control: 'MY NAME', value: chat.name, range: 'up to 32 bytes', method: 'POST', path: '/api/anc', body: { chat: { name: chat.name } }, read: '/api/anc → .chat.name' };
    if (hovered.dataset?.ancAddr !== undefined && picked > 0) {
      const seatIndex = picked - 1;
      const seats: unknown[] = Array.from({ length: SEATS }, () => null);
      seats[seatIndex] = { addr: chat.seats[seatIndex]?.addr || '239.40.7.2:5040/<sender>' };
      return { module: chatModule, does: chatDoes, control: `SEAT ${seatIndex + 2} ADDRESS`, value: chat.seats[seatIndex]?.addr ?? '', range: "'<group>[:<port>]' or 'mxl:<flow id>' or '@own' or 'NONE', then '/<sender>' (8 hex digits) to keep one person", method: 'POST', path: '/api/anc', body: { chat: { seats } }, read: `/api/anc → .chat.seats[${seatIndex}].addr` };
    }
    if (hovered.dataset?.ancSeatName !== undefined) {
      const seatIndex = +hovered.dataset.ancSeatName;
      const seats: unknown[] = Array.from({ length: SEATS }, () => null);
      seats[seatIndex] = { name: chat.seats[seatIndex]?.name || '<label>' };
      return { module: chatModule, does: chatDoes, control: `SEAT ${seatIndex + 2} NAME`, value: chat.seats[seatIndex]?.name ?? '', range: 'up to 32 bytes; empty = the name the talker sends', method: 'POST', path: '/api/anc', body: { chat: { seats } }, read: `/api/anc → .chat.seats[${seatIndex}].name` };
    }
    if (hovered.dataset?.ancSeat !== undefined) {
      const seatIndex = +hovered.dataset.ancSeat;
      const seats: unknown[] = Array.from({ length: SEATS }, () => null);
      seats[seatIndex] = { src: chat.seats[seatIndex]?.src || '<key>' };
      return { module: chatModule, does: chatDoes, control: `SEAT ${seatIndex + 2}`, value: chat.seats[seatIndex]?.src || chat.seats[seatIndex]?.group || '', range: "a Discovery key (.sources), '@own', 'mxl:<flow id>' (.chat.mxl_sources), '' (empty), or group + port", method: 'POST', path: '/api/anc', body: { chat: { seats } }, read: `/api/anc → .chat.seats[${seatIndex}]` };
    }
    const generatorKey = hovered.dataset?.ancGen;
    if (generatorKey) return { module: generatorModule, does: generatorDoes, control: generatorKey.toUpperCase(), value: String(generator[generatorKey as 'enable']), range: 'true | false', method: 'POST', path: '/api/anc', body: { gen: { [generatorKey]: !generator[generatorKey as 'enable'] } }, read: `/api/anc → .gen.${generatorKey}` };
    if (hovered.dataset?.ancEdit === 'caption') return { module: generatorModule, does: generatorDoes, control: 'CAPTION', value: generator.caption, range: 'up to 32 characters', method: 'POST', path: '/api/anc', body: { gen: { caption: generator.caption } }, read: '/api/anc → .gen.caption' };
    if (hovered.dataset?.ancEdit === 'text') return { module: generatorModule, does: generatorDoes, control: 'METADATA', value: generator.text, range: 'up to 255 characters; empty = the song', method: 'POST', path: '/api/anc', body: { gen: { text: generator.text } }, read: '/api/anc → .gen.text' };
    if (hovered.dataset?.ancRx === 'enable') return { module: receiverModule, does: receiverDoes, control: 'RECEIVE', value: String(receiver.enable), range: 'true | false', method: 'POST', path: '/api/anc', body: { rx: { enable: !receiver.enable } }, read: '/api/anc → .rx.enable' };
    if (hovered.dataset?.ancSrc !== undefined) return { module: receiverModule, does: receiverDoes, control: 'SOURCE', value: receiver.src || `${receiver.group}:${receiver.port}`, range: 'a Discovery key (.sources), or group + port', method: 'POST', path: '/api/anc', body: { rx: { src: receiver.src || '<key>' } }, read: '/api/anc → .rx.src' };
    return null;
  }
}
