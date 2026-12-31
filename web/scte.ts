/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd). */
/**
 * The SCTE (Society of Cable Telecommunications Engineers) bucket: the face of the SCTE 104 triggers that the Tap sends and judges
 * (ANC.WBSps.ca rust/src/scte.rs, /api/scte). Four modules:
 *
 *   M5041S SPLICE    the splice_insert orders: CUE OUT, CUE OUT NOW, CUE IN, CUE IN NOW, CANCEL, with the break length, the pre-roll and AUTO RETURN
 *   M5041T SIGNAL, M5041P PROGRAMME  a key for each trigger: a time_signal with a segmentation descriptor: the type (provider advertisement, placement opportunity, programme,
 *                    chapter, break, unscheduled event …), its length and the UPID (Unique Program Identifier)
 *   M5041B BREAKS    the break sequencer (a cue out for BREAK seconds, the cue in after them, again each EVERY seconds) and the HEARTBEAT (a splice_null each second);
 *                    INJECTOR: the connection that sends each order to an injector too, SCTE 104 over TCP (Transmission Control Protocol)
 *   M5041R RECEIVER  joins a stream, reads each SCTE 104 packet and judges it: OK, WARN or FAIL, with the reasons; the break that is open and its clock;
 *                    TCP: the listener that waits for automation systems and judges their orders
 *
 * The controls (issue #287): a momentary order is a square push button cap with its word in silkscreen beside it; the provider AD START is a
 * large red mushroom button; every switch is an Elma knob (two positions OFF and ON, or a detent for each choice), turned by the one knob
 * law (src/modules/knob-drag.ts).
 *
 * Why: the user asked for it (user, 2026-12-22: "a new bucket that handles SCTE triggers, a receiver to test things and validate and
 * also a few generators"). The view polls the Tap only while it shows.
 */

import { ShownTimer } from '../../src/modules/visible-loop';
import { tapBase } from '../../src/core/tap-base';
import { registerApiHover, type ApiTarget } from '../../src/app/api-hover';
import { patchRack } from '../../src/modules/rack-patch';
import { ELMA_KNOB } from '../../src/modules/elma-knob';
import { installKnobLaw } from '../../src/modules/knob-drag';
import './scte.css';
import { escapeMarkup } from '../../src/core/escape-markup';

const DAEMON = tapBase();

/** One log line of the receiver. */
export interface ScteEvent { at: number; message_number: number | null; summary: string; verdict: 'ok' | 'warn' | 'fail'; reasons: string[] }
/** What /api/scte says. */
export interface Scte {
  generator: {
    enable: boolean; heartbeat: boolean; group: string; port: number; sent: number; error: string; last_event_identifier: number;
    sequencer: { enable: boolean; break_seconds: number; every_seconds: number; pre_roll_milliseconds: number; state: string; seconds_left: number };
    log: string[];
  };
  receiver: {
    enable: boolean; group: string; port: number; packets: number; anc_packets: number; sequence_gaps: number; messages: number; repeats: number; ok: number; warnings: number; faults: number;
    other_anc: { did: string; sdid: string; name: string; count: number }[]; error: string;
    break: { event_identifier: number; seconds_run: number; seconds_expected: number | null } | null; events: ScteEvent[];
  };
  /** SCTE 104 over TCP (Transmission Control Protocol), the injector's end: it waits for automation systems. Missing from an Audio Tap of before it. */
  listener?: {
    enable: boolean; interface: string; port: number; listening: boolean; sessions: unknown[]; most_sessions: number;
    messages: number; ok: number; warnings: number; faults: number; error: string;
  };
  /** SCTE 104 over TCP, the automation system's end: the orders of the generators go to an injector too. Missing from an Audio Tap of before it. */
  connection?: { address: string; port: number; state: 'OFF' | 'OPENING' | 'OPEN'; sent: number; accepted: number; refused: number; unanswered: number; error: string; log: string[] };
}

const fresh = (): Scte => ({
  generator: { enable: false, heartbeat: false, group: '', port: 5040, sent: 0, error: '', last_event_identifier: 0, sequencer: { enable: false, break_seconds: 30, every_seconds: 120, pre_roll_milliseconds: 4000, state: 'OFF', seconds_left: 0 }, log: [] },
  receiver: { enable: false, group: '', port: 5040, packets: 0, anc_packets: 0, sequence_gaps: 0, messages: 0, repeats: 0, ok: 0, warnings: 0, faults: 0, other_anc: [], error: '', break: null, events: [] },
});

/** The settings of the splice and signal faces: kept in the page, sent with each order. */
const choice = { breakSeconds: 30, preRoll: 4000, autoReturn: true, typeIdentifier: 0x30, signalSeconds: 30, upid: '' };


/** The state of the face: the last reply, the poll and the listeners. Why: the face redraws only when the reply changes. */
class ScteState {
  reply: Scte = fresh();
  online = false;
  private listeners = new Set<() => void>();
  private shape = '';
  private timer = new ShownTimer(500, () => void this.poll());
  private busy = false;
  onChange(listener: () => void): void { this.listeners.add(listener); }
  private emit(): void { this.listeners.forEach((listener) => listener()); }
  watch(element: Element): void { this.timer.watch(element); }
  async poll(): Promise<void> {
    if (this.busy) return;
    this.busy = true;
    try {
      this.reply = await (await fetch(`${DAEMON}/api/scte`, { cache: 'no-store' })).json();
      this.online = true;
    } catch {
      if (this.online) { this.online = false; this.reply = fresh(); this.shape = ''; this.emit(); }
      return;
    } finally { this.busy = false; }
    const shape = JSON.stringify(this.reply, (key, value) => (key === 'seconds_left' || key === 'seconds_run' ? Math.round(value as number) : value));
    if (shape !== this.shape) { this.shape = shape; this.emit(); }
  }
  /** Sends a change. The next poll shows the true state. */
  set(change: { generator?: Record<string, unknown>; receiver?: Record<string, unknown>; listener?: Record<string, unknown>; connection?: Record<string, unknown> }): void {
    if (!this.online) return;
    void fetch(`${DAEMON}/api/scte`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(change) })
      .then(async (response) => { if (response.ok) { this.reply = await response.json(); this.shape = ''; this.emit(); } })
      .catch(() => {})
      .finally(() => { this.shape = ''; void this.poll(); });
  }
}

export const scte = new ScteState();

/** A momentary order: a square push button cap, its word in silkscreen beside it. A click on the word presses the cap too. */
const push = (on: boolean, data: string, word: string, title: string, disabled = false): string =>
  `<label class="scte-push" title="${escapeMarkup(title)}"><button type="button" class="wbs-key${on ? ' active' : ''}" ${data} aria-pressed="${on}" aria-label="${word}"${disabled ? ' disabled' : ''}></button><span>${word}</span></label>`;
const lamp = (state: 'lit' | 'bad' | '', title: string): string => `<i class="scte-lamp${state ? ` ${state}` : ''}" title="${escapeMarkup(title)}"></i>`;
const seconds = (value: number): string => (value >= 60 ? `${Math.floor(value / 60)}:${String(Math.round(value % 60)).padStart(2, '0')}` : `${Math.round(value)} S`);

/** A silkscreen group heading with its ruled line. */
const heading = (word: string): string => `<div class="scte-group"><span>${word}</span></div>`;

/** The knob angle of a detent: 45 degrees between neighbours (90 degrees for OFF and ON), not more than 270 degrees end to end, centred at the top. */
const detentAngle = (position: number, positions: number): number => {
  const sweep = positions === 2 ? 90 : Math.min(270, (positions - 1) * 45);
  return positions > 1 ? (position / (positions - 1) - 0.5) * sweep : 0;
};
/** A point on the silkscreen scale round a knob (a 100 by 100 box, 0 degrees at the top). */
const onScale = (angle: number, radius: number): [string, string] =>
  [(50 + radius * Math.sin((angle * Math.PI) / 180)).toFixed(1), (50 - radius * Math.cos((angle * Math.PI) / 180)).toFixed(1)];

/**
 * A detented Elma knob: a native range, one step for each choice, over the knob art, with a silkscreen scale and the value under it.
 * `words` are the names of the detents. Two positions print their names on the scale; more positions print a mark for each.
 */
function knob(data: string, legend: string, words: string[], position: number, title: string, disabled: boolean, shown = words[position] ?? ''): string {
  const positions = words.length;
  const marks = words.map((word, index) => {
    const angle = detentAngle(index, positions);
    const [inner, outer] = [onScale(angle, 39), onScale(angle, 45)];
    const [left, top] = onScale(angle, 64);
    return `<path d="M${inner.join(' ')}L${outer.join(' ')}"/>${positions === 2 ? `<text x="${left}" y="${top}">${word}</text>` : ''}`;
  }).join('');
  const angle = detentAngle(position, positions);
  return `<div class="scte-knob" title="${escapeMarkup(title)}"><b class="scte-legend">${legend}</b>
    <div class="wr-pan" style="--rot:${angle}deg"><svg class="scte-scale" viewBox="0 0 100 100" aria-hidden="true">${marks}</svg>${ELMA_KNOB}
      <input type="range" class="wr-mix-pan" ${data} min="0" max="${positions - 1}" step="1" value="${position}" data-words="${escapeMarkup(words.join('|'))}" aria-label="${legend}" aria-valuetext="${escapeMarkup(shown)}"${disabled ? ' disabled' : ''}></div>
    <output>${escapeMarkup(shown)}</output></div>`;
}

/** A two-position knob: OFF and ON. */
const switchKnob = (data: string, legend: string, on: boolean, title: string, disabled: boolean): string =>
  knob(data, legend, ['OFF', 'ON'], on ? 1 : 0, title, disabled);

/** A selector knob over numbers: the detent nearest the value, the true value shown under it. */
function selectorKnob(data: string, legend: string, values: number[], value: number, name: (value: number) => string, title: string, disabled: boolean): string {
  const position = values.reduce((best, each, index) => (Math.abs(each - value) < Math.abs(values[best]! - value) ? index : best), 0);
  return knob(`${data} data-values="${values.join(',')}"`, legend, values.map(name), position, title, disabled, name(value));
}

/** The M5041S splice orders. */
function spliceHtml(): string {
  const generator = scte.reply.generator, idle = scte.online ? '' : ' ir-idle';
  return `<section class="wbs-mod ir-mod scte-mod" data-rack-units="2" style="--rack-units:2" data-card="SCTE Splice" aria-label="M5041S SCTE splice" title="M5041S: SCTE 104 splice_insert orders">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5041S</span></div>
    <div class="wbs-mod-grp${idle}"><div class="scte-row">${lamp(generator.enable && !generator.error ? 'lit' : generator.error ? 'bad' : '', generator.error || 'the generator sends when an order is given')}<b>SPLICE</b><span class="scte-readout" title="Event number of the last cue out">EVENT ${generator.last_event_identifier || '—'}</span></div></div>
    <div class="wbs-mod-grp${idle}">${heading('CUE')}<div class="scte-pushes">
      ${push(false, 'data-scte-splice="cue_out"', 'CUE OUT', 'splice_insert type 1: leave the programme at the pre-roll from now, for the BREAK length', !scte.online)}
      ${push(false, 'data-scte-splice="cue_out_now"', 'CUE OUT NOW', 'splice_insert type 2: leave the programme at once', !scte.online)}
      ${push(false, 'data-scte-splice="cue_in"', 'CUE IN', 'splice_insert type 3: return to the programme at the pre-roll from now', !scte.online)}
      ${push(false, 'data-scte-splice="cue_in_now"', 'CUE IN NOW', 'splice_insert type 4: return at once', !scte.online)}
      ${push(false, 'data-scte-splice="cancel"', 'CANCEL', 'splice_insert type 5: cancel the event of the last cue out', !scte.online)}
    </div></div>
    <div class="wbs-mod-grp${idle}">${heading('TIMING')}<div class="scte-knobs">
      ${selectorKnob('data-scte-choice="breakSeconds"', 'BREAK', [15, 30, 60, 90, 120, 180, 300], choice.breakSeconds, seconds, 'Break length', !scte.online)}
      ${selectorKnob('data-scte-choice="preRoll"', 'PRE-ROLL', [0, 2000, 4000, 5000, 8000], choice.preRoll, (value) => (value ? `${value / 1000} S` : 'NONE'), 'Pre-roll', !scte.online)}
      ${switchKnob('data-scte-choice="autoReturn"', 'AUTO RETURN', choice.autoReturn, 'The splicer returns to the programme by itself when the BREAK is over', !scte.online)}
    </div></div>
    <div class="wbs-mod-does">SCTE SPLICE</div></section>`;
}

/** One trigger of a signal module: the segmentation type and the word on its key. */
type Trigger = [number, string];

/** The M5041T and M5041P keys, group by group (SCTE 35 table 22). */
const COMMERCIAL: [string, Trigger[]][] = [
  ['PROVIDER', [[0x30, 'AD START'], [0x31, 'AD END'], [0x34, 'PLACEMENT START'], [0x35, 'PLACEMENT END'], [0x3C, 'PROMO START'], [0x3D, 'PROMO END']]],
  ['DISTRIBUTOR', [[0x32, 'AD START'], [0x33, 'AD END'], [0x36, 'PLACEMENT START'], [0x37, 'PLACEMENT END']]],
];
const PROGRAMME: [string, Trigger[]][] = [
  ['PROGRAM', [[0x10, 'START'], [0x11, 'END'], [0x12, 'EARLY TERMINATION'], [0x14, 'RESUMPTION']]],
  ['CHAPTER', [[0x20, 'START'], [0x21, 'END']]],
  ['BREAK', [[0x22, 'START'], [0x23, 'END']]],
  ['UNSCHEDULED', [[0x40, 'START'], [0x41, 'END']]],
  ['CONTENT', [[0x01, 'IDENTIFICATION']]],
];

/** The provider AD START, the main control of M5041T: a large red mushroom push button. */
const mushroom = (type: number, group: string, word: string): string =>
  `<div class="scte-mushroom-ring"><button type="button" class="scte-mushroom${choice.typeIdentifier === type ? ' active' : ''}" data-scte-type="${type}" aria-pressed="${choice.typeIdentifier === type}" aria-label="${group} ${word}" title="Send a time_signal: ${group} ${word} (segmentation type ${hexadecimal(type)})"${scte.online ? '' : ' disabled'}><span>${word}</span></button></div>`;
const hexadecimal = (type: number): string => `0x${type.toString(16).toUpperCase().padStart(2, '0')}`;

/** A signal module: SEND and CANCEL at the top, then one trigger button for each segmentation type. `big` is the type that has the mushroom. */
function signalModule(model: string, card: string, does: string, groups: [string, Trigger[]][], field: string, big?: number): string {
  const idle = scte.online ? '' : ' ir-idle';
  const triggers = groups.map(([group, list]) => `<div class="wbs-mod-grp${idle}">${heading(group)}${list.filter(([type]) => type === big).map(([type, word]) => mushroom(type, group, word)).join('')}<div class="scte-pushes">${list.filter(([type]) => type !== big).map(([type, word]) =>
    push(choice.typeIdentifier === type, `data-scte-type="${type}"`, word, `Send a time_signal: ${group} ${word} (segmentation type ${hexadecimal(type)})`, !scte.online)).join('')}</div></div>`).join('');
  return `<section class="wbs-mod ir-mod scte-mod scte-signal" data-rack-units="2" style="--rack-units:2" data-card="${card}" aria-label="${model} ${card}" title="${model}: a time_signal with a segmentation descriptor">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>${model}</span></div>
    <div class="wbs-mod-grp${idle}"><div class="scte-pushes">
      ${push(false, 'data-scte-signal="send"', 'SEND', 'Send the lit trigger again', !scte.online)}
      ${push(false, 'data-scte-signal="cancel"', 'CANCEL', 'Send the lit event with segmentation_event_cancel_indicator on', !scte.online)}
    </div></div>
    ${triggers}
    <div class="wbs-mod-grp${idle}">${field}</div>
    <div class="wbs-mod-does">${does}</div></section>`;
}

/** The M5041T and M5041P time signals: the commercial types, then the programme types. */
function signalHtml(): string {
  return signalModule('M5041T', 'SCTE Signal', 'SCTE SIGNAL', COMMERCIAL,
    `<div class="scte-knobs">${selectorKnob('data-scte-choice="signalSeconds"', 'LENGTH', [0, 15, 30, 60, 120, 300, 1800, 3600], choice.signalSeconds, (value) => (value ? seconds(value) : 'NOT TOLD'), 'Segmentation length', !scte.online)}</div>`, 0x30)
    + signalModule('M5041P', 'SCTE Programme', 'SCTE PROGRAMME', PROGRAMME,
      `<label class="scte-field">${heading('UPID')}<input data-scte-text="upid" value="${escapeMarkup(choice.upid)}" maxlength="60" placeholder="AD-ID OR URN (OPTIONAL)" aria-label="UPID (Unique Program Identifier)"/></label>`);
}

/** An address field shows `address:port`, or nothing while no address is set. */
const addressText = (address: string, port: number): string => (address ? `${address}:${port}` : '');

/** The INJECTOR group of M5041B: the connection that sends each order of the generators to an injector too (SCTE 104 over TCP). */
function injectorHtml(): string {
  const connection = scte.reply.connection, off = !scte.online || !connection, idle = off ? ' ir-idle' : '';
  const state = !scte.online ? 'NO TAP' : !connection ? 'NOT IN THIS TAP' : connection.error ? connection.error.toUpperCase() : `${connection.state}  ${connection.accepted} OK  ${connection.refused} REFUSED  ${connection.unanswered} LOST`;
  const lampState = !connection ? '' : connection.error ? 'bad' : connection.state === 'OPEN' ? 'lit' : '';
  return `<div class="wbs-mod-grp${idle}">${heading('INJECTOR')}<div class="scte-row scte-link">${lamp(lampState, 'Green while the connection to the injector is open. Red for a fault.')}
      ${switchKnob('data-scte-connect', 'CONNECT', !!connection && connection.state !== 'OFF', 'Open the connection to the injector. It never opens by itself, and it does not come back after a fault.', off)}
      <span class="scte-address scte-shown" data-scte-injector aria-label="Injector address and port" title="The injector or splicer. Set it through the API: POST /api/scte {connection: {address, port}}. The Tap keeps it.">${escapeMarkup((connection && addressText(connection.address, connection.port)) || 'NO ADDRESS')}</span></div>
    <div class="scte-link-state" data-scte-injector-state title="${escapeMarkup(connection?.log[0] ?? '')}">${escapeMarkup(state)}</div></div>`;
}

/** The TCP group of M5041R: the listener that waits for automation systems and judges their orders (SCTE 104 over TCP). */
function listenerHtml(): string {
  const listener = scte.reply.listener, off = !scte.online || !listener, idle = off ? ' ir-idle' : '';
  const state = !scte.online ? 'NO TAP' : !listener ? 'NOT IN THIS TAP' : listener.error ? listener.error.toUpperCase()
    : `${listener.listening ? `${listener.sessions.length} OF ${listener.most_sessions} CONNECTED` : 'OFF'}  ${listener.messages} MESSAGES  ${listener.ok} OK  ${listener.warnings} WARN  ${listener.faults} FAIL`;
  const lampState = !listener ? '' : listener.error ? 'bad' : listener.listening ? 'lit' : '';
  return `<div class="wbs-mod-grp${idle}">${heading('TCP')}<div class="scte-row scte-link">${lamp(lampState, 'Green while the listener waits for automation systems. Red for a fault.')}
      ${switchKnob('data-scte-listen', 'LISTEN', !!listener?.enable, 'Wait for automation systems on INTERFACE:PORT and judge their orders. It is off after each start of the Tap.', off)}
      <span class="scte-address scte-shown" data-scte-interface aria-label="Listener interface and port" title="Where the listener waits (127.0.0.1: this computer only). Set it through the API: POST /api/scte {listener: {interface, port}}. The Tap keeps it.">${escapeMarkup((listener && addressText(listener.interface, listener.port)) || 'NO ADDRESS')}</span></div>
    <div class="scte-link-state" data-scte-listener-state>${escapeMarkup(state)}</div></div>`;
}

/** The M5041B break sequencer and the heartbeat. */
function breaksHtml(): string {
  const generator = scte.reply.generator, sequencer = generator.sequencer, idle = scte.online ? '' : ' ir-idle';
  const state = !scte.online ? 'NO TAP' : sequencer.state === 'IN BREAK' ? `IN BREAK ${seconds(sequencer.seconds_left)}` : sequencer.state === 'WAITING' ? `NEXT IN ${seconds(sequencer.seconds_left)}` : 'OFF';
  return `<section class="wbs-mod ir-mod scte-mod" data-rack-units="2" style="--rack-units:2" data-card="SCTE Breaks" aria-label="M5041B SCTE break sequencer" title="M5041B: a break each EVERY seconds">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5041B</span></div>
    <div class="wbs-mod-grp${idle}"><div class="scte-row">${lamp(sequencer.enable ? (sequencer.state === 'IN BREAK' ? 'bad' : 'lit') : '', state)}<b>BREAKS</b><span class="scte-readout" data-scte-state>${state}</span></div></div>
    <div class="wbs-mod-grp${idle}">${heading('RUN')}<div class="scte-knobs">
      ${switchKnob('data-scte-sequencer', 'SEQUENCE', sequencer.enable, 'Cue out for BREAK seconds, cue in after them, and again each EVERY seconds', !scte.online)}
      ${switchKnob('data-scte-heartbeat', 'HEARTBEAT', generator.heartbeat, 'A splice_null each second: the splicer answers it, so the link is known to be alive', !scte.online)}
    </div></div>
    <div class="wbs-mod-grp${idle}">${heading('TIMING')}<div class="scte-knobs">
      ${selectorKnob('data-scte-sequence="break_seconds"', 'BREAK', [10, 15, 30, 60, 90, 120, 180], sequencer.break_seconds, seconds, 'Break length', !scte.online)}
      ${selectorKnob('data-scte-sequence="every_seconds"', 'EVERY', [30, 60, 120, 180, 300, 600, 900, 1800], sequencer.every_seconds, seconds, 'A break each EVERY seconds', !scte.online)}
    </div></div>
    ${injectorHtml()}
    <div class="wbs-mod-grp${idle}">${heading('SENT')}</div>
    <div class="wbs-mod-grp scte-log${idle}" aria-label="Sent">${generator.log.slice(0, 5).map((line) => `<div>${escapeMarkup(line)}</div>`).join('') || '<div class="scte-none">NOTHING SENT</div>'}</div>
    <div class="wbs-mod-does">SCTE BREAKS</div></section>`;
}

/** The M5041R receiver and judge. */
function receiverHtml(): string {
  const receiver = scte.reply.receiver, idle = scte.online ? '' : ' ir-idle';
  const live = scte.online && receiver.enable && !receiver.error && receiver.packets > 0;
  const open = receiver.break;
  const clock = open ? `IN BREAK #${open.event_identifier}  ${seconds(open.seconds_run)}${open.seconds_expected ? ` OF ${seconds(open.seconds_expected)}` : ''}` : 'IN PROGRAMME';
  const share = open && open.seconds_expected ? Math.min(100, (open.seconds_run / open.seconds_expected) * 100) : open ? 100 : 0;
  const rows = receiver.events.slice(0, 12).map((event) => `<div class="scte-event scte-${event.verdict}" title="${escapeMarkup(event.reasons.join('\n') || 'no findings')}">
      <b>${event.verdict === 'ok' ? 'OK' : event.verdict === 'warn' ? 'WARN' : 'FAIL'}</b><span>${event.message_number === null ? '' : `#${event.message_number} `}${escapeMarkup(event.summary)}</span>
      ${event.reasons.map((reason) => `<small>${escapeMarkup(reason)}</small>`).join('')}</div>`).join('');
  return `<section class="wbs-mod ir-mod scte-mod scte-rx" data-rack-units="4" style="--rack-units:4" data-card="SCTE Receiver" aria-label="M5041R SCTE receiver" title="M5041R: reads SCTE 104 triggers and judges them">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5041R</span></div>
    <div class="wbs-mod-grp${idle}"><div class="scte-row">${lamp(receiver.error ? 'bad' : live ? 'lit' : '', receiver.error || (live ? 'packets come' : 'no packets'))}
      ${switchKnob('data-scte-rx="enable"', 'RECEIVE', receiver.enable, 'Join the stream and judge each SCTE 104 packet', !scte.online)}
      <input class="scte-address" data-scte-address value="${escapeMarkup(receiver.group ? `${receiver.group}:${receiver.port}` : '')}" aria-label="Group and port" title="The stream: group:port (this Tap's own generator is the default)" placeholder="GROUP:PORT"/>
      ${push(false, 'data-scte-rx="clear"', 'CLEAR', 'Forget the log and the counts', !scte.online)}</div></div>
    ${listenerHtml()}
    <div class="wbs-mod-grp${idle} scte-counts">
      <span title="SCTE 104 messages judged (repeats not counted)">MESSAGES <b>${receiver.messages}</b></span><span title="Repeats of a message just judged">REPEATS <b>${receiver.repeats}</b></span>
      <span class="scte-ok" title="Messages with no finding">OK <b>${receiver.ok}</b></span><span class="scte-warn" title="Messages with a warning">WARN <b>${receiver.warnings}</b></span><span class="scte-fail" title="Messages with a fault">FAIL <b>${receiver.faults}</b></span>
      <span class="${receiver.sequence_gaps ? 'scte-fail' : ''}" title="RTP sequence gaps: packets lost">GAPS <b>${receiver.sequence_gaps}</b></span></div>
    <div class="wbs-mod-grp${idle}"><div class="scte-state${open ? ' scte-break' : ''}" data-scte-break><span>${clock}</span><i style="width:${share.toFixed(0)}%"></i></div></div>
    <div class="wbs-mod-grp scte-events${idle}" aria-label="Judged messages">${rows || `<div class="scte-none">${receiver.enable ? 'WAITING FOR A TRIGGER' : 'PRESS RECEIVE'}</div>`}</div>
    <div class="wbs-mod-does">SCTE RECEIVER</div></section>`;
}

/** The view of the SCTE bucket. Why: the XTM (Ward-Beck XTM console; src/app.ts) mounts it on its own page. */
export class ScteView {
  /** A hand is on a knob: the face waits to redraw, so that the knob under the hand stays. */
  private held = false;

  constructor(private host: HTMLElement) {}

  build(): this {
    this.host.dataset.rackAlign = 'centre';
    installKnobLaw();
    scte.onChange(() => this.render());
    scte.watch(this.host);
    this.render();
    this.host.addEventListener('click', (clickEvent) => this.click(clickEvent));
    this.host.addEventListener('change', (changeEvent) => this.change(changeEvent));
    this.host.addEventListener('input', (inputEvent) => this.turn(inputEvent));
    this.host.addEventListener('pointerdown', (pointerEvent) => this.hold(pointerEvent), true);
    registerApiHover((element) => this.apiOf(element));
    return this;
  }

  private render(): void {
    if (this.held) return;
    const active = this.host.contains(document.activeElement) ? document.activeElement as HTMLElement : null;
    if (active?.matches('input:not([type="range"])')) return;
    const kept = active && Array.from(active.attributes).find((attribute) => attribute.name.startsWith('data-scte-'));
    patchRack(this.host, `<div class="wbs-bay ir-bay scte-bay">${spliceHtml()}${signalHtml()}${breaksHtml()}${receiverHtml()}</div>`);
    // A knob shows what was drawn: a change that the Tap did not take goes back, also when the drawing is the same as before.
    for (const range of this.host.querySelectorAll<HTMLInputElement>('input[type="range"]')) {
      if (range.value !== range.defaultValue) range.value = range.defaultValue;
      this.show(range);
    }
    // A module that was drawn again keeps the keyboard on the same control.
    if (active && kept && !active.isConnected) this.host.querySelector<HTMLElement>(`[${kept.name}="${kept.value}"]`)?.focus({ preventScroll: true });
  }

  /** Turns the art of a knob and its value line to where its range is. */
  private show(range: HTMLInputElement): void {
    const words = range.dataset.words!.split('|'), position = Number(range.value);
    range.closest<HTMLElement>('.wr-pan')!.style.setProperty('--rot', `${detentAngle(position, words.length)}deg`);
    // The line under a knob keeps a true value between two detents (the Tap can have one), until the knob is turned.
    if (range.value === range.defaultValue) return;
    range.setAttribute('aria-valuetext', words[position]!);
    range.closest('.scte-knob')!.querySelector('output')!.textContent = words[position]!;
  }

  private hold(pointerEvent: PointerEvent): void {
    if (!(pointerEvent.target as Element).matches('input[type="range"]:not(:disabled)')) return;
    this.held = true;
    const release = (): void => {
      removeEventListener('pointerup', release, true);
      removeEventListener('pointercancel', release, true);
      // After the knob law has sent its change event.
      setTimeout(() => { this.held = false; this.render(); });
    };
    addEventListener('pointerup', release, true);
    addEventListener('pointercancel', release, true);
  }

  /** A knob moves: the art and the value follow at once, and a setting of the page is kept. */
  private turn(inputEvent: Event): void {
    const range = inputEvent.target as HTMLInputElement;
    if (range.type !== 'range') return;
    this.show(range);
    const name = range.dataset.scteChoice as keyof typeof choice | undefined;
    if (name === 'autoReturn') choice.autoReturn = range.value === '1';
    else if (name) (choice[name] as number) = Number(range.dataset.values!.split(',')[Number(range.value)]);
  }

  private click(clickEvent: Event): void {
    const target = (clickEvent.target as HTMLElement).closest<HTMLElement>('button');
    if (!target || (target as HTMLButtonElement).disabled) return;
    const splice = target.dataset.scteSplice;
    if (splice) {
      scte.set({ generator: { splice: { action: splice, duration_seconds: choice.breakSeconds, pre_roll_milliseconds: choice.preRoll, auto_return: choice.autoReturn } } });
      return;
    }
    const type = target.dataset.scteType;
    if (type) choice.typeIdentifier = Number(type);
    const signal = type ? 'send' : target.dataset.scteSignal;
    if (signal) {
      scte.set({ generator: { segment: { type_identifier: choice.typeIdentifier, duration_seconds: choice.signalSeconds, upid: choice.upid, cancel: signal === 'cancel', pre_roll_milliseconds: choice.preRoll } } });
      this.render();
      return;
    }
    if (target.dataset.scteRx === 'clear') scte.set({ receiver: { clear: true } });
  }

  private change(changeEvent: Event): void {
    const target = changeEvent.target as HTMLInputElement;
    // A knob that sends to the Tap does so here: when the hand lets go, at a wheel step or at an arrow key.
    if (target.type === 'range') {
      const on = target.value === '1';
      if (target.dataset.scteSequencer !== undefined) scte.set({ generator: { sequencer: { enable: on } } });
      if (target.dataset.scteHeartbeat !== undefined) scte.set({ generator: { heartbeat: on } });
      if (target.dataset.scteRx === 'enable') scte.set({ receiver: { enable: on } });
      if (target.dataset.scteConnect !== undefined) scte.set({ connection: { connect: on } });
      if (target.dataset.scteListen !== undefined) scte.set({ listener: { enable: on } });
      const sequence = target.dataset.scteSequence;
      if (sequence) scte.set({ generator: { sequencer: { [sequence]: Number(target.dataset.values!.split(',')[Number(target.value)]) } } });
      return;
    }
    if (target.dataset.scteText === 'upid') { choice.upid = target.value; return; }
    if (target.dataset.scteAddress !== undefined) {
      const [group, port] = target.value.trim().split(':');
      scte.set({ receiver: { group, ...(port ? { port: Number(port) } : {}), enable: true } });
    }
  }

  /** What the API (Application Programming Interface) hover shows for an element of the face. */
  private apiOf(element: Element): ApiTarget | null {
    if (!element.closest('.scte-mod')) return null;
    const does = 'SCTE 104 triggers over ST 2110-40 ancillary data (DID 41 / SDID 07): generators and a receiver that judges each trigger';
    const module = element.closest('.scte-mod')?.getAttribute('aria-label') ?? 'SCTE';
    const named = element.closest('.scte-push, .scte-knob, .scte-mushroom, input');
    const control = named?.querySelector('span, .scte-legend')?.textContent?.trim() || named?.getAttribute('aria-label') || element.getAttribute('aria-label') || 'SCTE';
    return { module, does, control, value: '', range: 'see body', method: 'POST', path: '/api/scte', body: { generator: { splice: { action: 'cue_out', duration_seconds: choice.breakSeconds, pre_roll_milliseconds: choice.preRoll, auto_return: choice.autoReturn } } } };
  }
}
