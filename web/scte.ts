/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck Systems Ltd). */
/**
 * The SCTE (Society of Cable Telecommunications Engineers) bucket: the face of the SCTE 104 triggers that the Tap sends and judges
 * (ANC.WBSps.ca rust/src/scte.rs, /api/scte). Four modules:
 *
 *   M5041S SPLICE    the splice_insert orders: CUE OUT, CUE OUT NOW, CUE IN, CUE IN NOW, CANCEL, with the break length, the pre-roll and AUTO RETURN
 *   M5041T SIGNAL, M5041P PROGRAMME  a key for each trigger: a time_signal with a segmentation descriptor: the type (provider advertisement, placement opportunity, programme,
 *                    chapter, break, unscheduled event …), its length and the UPID (Unique Program Identifier)
 *   M5041B BREAKS    the break sequencer (a cue out for BREAK seconds, the cue in after them, again each EVERY seconds) and the HEARTBEAT (a splice_null each second)
 *   M5041R RECEIVER  joins a stream, reads each SCTE 104 packet and judges it: OK, WARN or FAIL, with the reasons; the break that is open and its clock
 *
 * Why: the user asked for it (user, 2026-12-22: "a new bucket that handles SCTE triggers, a receiver to test things and validate and
 * also a few generators"). The view polls the Tap only while it shows.
 */

import { ShownTimer } from '../../src/modules/visible-loop';
import { tapBase } from '../../src/core/tap-base';
import { registerApiHover, type ApiTarget } from '../../src/app/api-hover';
import { patchRack } from '../../src/modules/rack-patch';
import './scte.css';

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
}

const fresh = (): Scte => ({
  generator: { enable: false, heartbeat: false, group: '', port: 5040, sent: 0, error: '', last_event_identifier: 0, sequencer: { enable: false, break_seconds: 30, every_seconds: 120, pre_roll_milliseconds: 4000, state: 'OFF', seconds_left: 0 }, log: [] },
  receiver: { enable: false, group: '', port: 5040, packets: 0, anc_packets: 0, sequence_gaps: 0, messages: 0, repeats: 0, ok: 0, warnings: 0, faults: 0, other_anc: [], error: '', break: null, events: [] },
});

/** The settings of the splice and signal faces: kept in the page, sent with each order. */
const choice = { breakSeconds: 30, preRoll: 4000, autoReturn: true, typeIdentifier: 0x30, signalSeconds: 30, upid: '' };

const escapeHtml = (value: unknown): string => String(value ?? '').replace(/[&<>"]/g, (character) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[character]!));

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
  set(change: { generator?: Record<string, unknown>; receiver?: Record<string, unknown> }): void {
    if (!this.online) return;
    void fetch(`${DAEMON}/api/scte`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(change) })
      .then(async (response) => { if (response.ok) { this.reply = await response.json(); this.shape = ''; this.emit(); } })
      .catch(() => {})
      .finally(() => { this.shape = ''; void this.poll(); });
  }
}

export const scte = new ScteState();

const key = (on: boolean, data: string, label: string, title: string, disabled = false): string =>
  `<button type="button" class="wbs-key${on ? ' active' : ''}" ${data} aria-pressed="${on}" title="${escapeHtml(title)}"${disabled ? ' disabled' : ''}>${label}</button>`;
const lamp = (state: 'lit' | 'bad' | '', title: string): string => `<i class="scte-lamp${state ? ` ${state}` : ''}" title="${escapeHtml(title)}"></i>`;
const options = (values: [number, string][], selected: number): string => values.map(([value, name]) => `<option value="${value}"${value === selected ? ' selected' : ''}>${escapeHtml(name)}</option>`).join('');
const seconds = (value: number): string => (value >= 60 ? `${Math.floor(value / 60)}:${String(Math.round(value % 60)).padStart(2, '0')}` : `${Math.round(value)} S`);

/** The M5041S splice orders. */
function spliceHtml(): string {
  const generator = scte.reply.generator, idle = scte.online ? '' : ' ir-idle';
  const breakChoices: [number, string][] = [15, 30, 60, 90, 120, 180, 300].map((value) => [value, seconds(value)]);
  const rollChoices: [number, string][] = [[0, 'NONE'], [2000, '2 S'], [4000, '4 S'], [5000, '5 S'], [8000, '8 S']];
  return `<section class="wbs-mod ir-mod scte-mod" data-rack-units="2" style="--rack-units:2" data-card="SCTE Splice" aria-label="M5041S SCTE splice" title="M5041S: SCTE 104 splice_insert orders">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5041S</span></div>
    <div class="wbs-mod-grp${idle}"><div class="scte-row">${lamp(generator.enable && !generator.error ? 'lit' : generator.error ? 'bad' : '', generator.error || 'the generator sends when an order is given')}<b>SPLICE</b><span class="scte-readout" title="Event number of the last cue out">EVENT ${generator.last_event_identifier || '—'}</span></div></div>
    <div class="wbs-mod-grp${idle}"><div class="wbs-keys" style="--wbs-keys:2">
      ${key(false, 'data-scte-splice="cue_out"', 'CUE OUT', 'splice_insert type 1: leave the programme at the pre-roll from now, for the BREAK length', !scte.online)}
      ${key(false, 'data-scte-splice="cue_out_now"', 'CUE OUT NOW', 'splice_insert type 2: leave the programme at once', !scte.online)}
      ${key(false, 'data-scte-splice="cue_in"', 'CUE IN', 'splice_insert type 3: return to the programme at the pre-roll from now', !scte.online)}
      ${key(false, 'data-scte-splice="cue_in_now"', 'CUE IN NOW', 'splice_insert type 4: return at once', !scte.online)}
    </div></div>
    <div class="wbs-mod-grp${idle}"><div class="wbs-keys" style="--wbs-keys:1">${key(false, 'data-scte-splice="cancel"', 'CANCEL', 'splice_insert type 5: cancel the event of the last cue out', !scte.online)}</div></div>
    <div class="wbs-mod-grp${idle}"><label class="scte-field">BREAK<select data-scte-choice="breakSeconds" aria-label="Break length">${options(breakChoices, choice.breakSeconds)}</select></label>
      <label class="scte-field">PRE-ROLL<select data-scte-choice="preRoll" aria-label="Pre-roll">${options(rollChoices, choice.preRoll)}</select></label>
      ${key(choice.autoReturn, 'data-scte-toggle="autoReturn"', 'AUTO RETURN', 'The splicer returns to the programme by itself when the BREAK is over')}</div>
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

/** A signal module: SEND and CANCEL at the top, then one trigger key for each segmentation type. */
function signalModule(model: string, card: string, does: string, groups: [string, Trigger[]][], field: string): string {
  const idle = scte.online ? '' : ' ir-idle';
  const triggers = groups.map(([group, list]) => `<div class="wbs-mod-grp${idle}"><div class="scte-group">${group}</div><div class="wbs-keys" style="--wbs-keys:2">${list.map(([type, word]) =>
    key(choice.typeIdentifier === type, `data-scte-type="${type}"`, word, `Send a time_signal: ${group} ${word} (segmentation type 0x${type.toString(16).toUpperCase().padStart(2, '0')})`, !scte.online)).join('')}</div></div>`).join('');
  return `<section class="wbs-mod ir-mod scte-mod scte-signal" data-rack-units="2" style="--rack-units:2" data-card="${card}" aria-label="${model} ${card}" title="${model}: a time_signal with a segmentation descriptor">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>${model}</span></div>
    <div class="wbs-mod-grp${idle}"><div class="wbs-keys" style="--wbs-keys:2">
      ${key(false, 'data-scte-signal="send"', 'SEND', 'Send the lit trigger again', !scte.online)}
      ${key(false, 'data-scte-signal="cancel"', 'CANCEL', 'Send the lit event with segmentation_event_cancel_indicator on', !scte.online)}
    </div></div>
    ${triggers}
    <div class="wbs-mod-grp${idle}">${field}</div>
    <div class="wbs-mod-does">${does}</div></section>`;
}

/** The M5041T and M5041P time signals: the commercial types, then the programme types. */
function signalHtml(): string {
  const lengths: [number, string][] = [0, 15, 30, 60, 120, 300, 1800, 3600].map((value) => [value, value ? seconds(value) : 'NOT TOLD']);
  return signalModule('M5041T', 'SCTE Signal', 'SCTE SIGNAL', COMMERCIAL,
    `<label class="scte-field">LENGTH<select data-scte-choice="signalSeconds" aria-label="Segmentation length">${options(lengths, choice.signalSeconds)}</select></label>`)
    + signalModule('M5041P', 'SCTE Programme', 'SCTE PROGRAMME', PROGRAMME,
      `<label class="scte-field">UPID<input data-scte-text="upid" value="${escapeHtml(choice.upid)}" maxlength="60" placeholder="AD-ID OR URN (OPTIONAL)" aria-label="UPID (Unique Program Identifier)"/></label>`);
}

/** The M5041B break sequencer and the heartbeat. */
function breaksHtml(): string {
  const generator = scte.reply.generator, sequencer = generator.sequencer, idle = scte.online ? '' : ' ir-idle';
  const breakChoices: [number, string][] = [10, 15, 30, 60, 90, 120, 180].map((value) => [value, seconds(value)]);
  const everyChoices: [number, string][] = [30, 60, 120, 180, 300, 600, 900, 1800].map((value) => [value, seconds(value)]);
  const state = !scte.online ? 'NO TAP' : sequencer.state === 'IN BREAK' ? `IN BREAK ${seconds(sequencer.seconds_left)}` : sequencer.state === 'WAITING' ? `NEXT IN ${seconds(sequencer.seconds_left)}` : 'OFF';
  return `<section class="wbs-mod ir-mod scte-mod" data-rack-units="2" style="--rack-units:2" data-card="SCTE Breaks" aria-label="M5041B SCTE break sequencer" title="M5041B: a break each EVERY seconds">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5041B</span></div>
    <div class="wbs-mod-grp${idle}"><div class="scte-row">${lamp(sequencer.enable ? (sequencer.state === 'IN BREAK' ? 'bad' : 'lit') : '', state)}<b>BREAKS</b><span class="scte-readout" data-scte-state>${state}</span></div></div>
    <div class="wbs-mod-grp${idle}"><div class="wbs-keys" style="--wbs-keys:2">
      ${key(sequencer.enable, 'data-scte-sequencer="toggle"', 'SEQUENCE', sequencer.enable ? 'Stop the sequencer' : 'Cue out for BREAK seconds, cue in after them, and again each EVERY seconds', !scte.online)}
      ${key(generator.heartbeat, 'data-scte-heartbeat="toggle"', 'HEARTBEAT', 'A splice_null each second: the splicer answers it, so the link is known to be alive', !scte.online)}
    </div></div>
    <div class="wbs-mod-grp${idle}"><label class="scte-field">BREAK<select data-scte-sequence="break_seconds" aria-label="Break length">${options(breakChoices, sequencer.break_seconds)}</select></label>
      <label class="scte-field">EVERY<select data-scte-sequence="every_seconds" aria-label="Every">${options(everyChoices, sequencer.every_seconds)}</select></label></div>
    <div class="wbs-mod-grp scte-log${idle}" aria-label="Sent">${generator.log.slice(0, 5).map((line) => `<div>${escapeHtml(line)}</div>`).join('') || '<div class="scte-none">NOTHING SENT</div>'}</div>
    <div class="wbs-mod-does">SCTE BREAKS</div></section>`;
}

/** The M5041R receiver and judge. */
function receiverHtml(): string {
  const receiver = scte.reply.receiver, idle = scte.online ? '' : ' ir-idle';
  const live = scte.online && receiver.enable && !receiver.error && receiver.packets > 0;
  const open = receiver.break;
  const clock = open ? `IN BREAK #${open.event_identifier}  ${seconds(open.seconds_run)}${open.seconds_expected ? ` OF ${seconds(open.seconds_expected)}` : ''}` : 'IN PROGRAMME';
  const share = open && open.seconds_expected ? Math.min(100, (open.seconds_run / open.seconds_expected) * 100) : open ? 100 : 0;
  const rows = receiver.events.slice(0, 12).map((event) => `<div class="scte-event scte-${event.verdict}" title="${escapeHtml(event.reasons.join('\n') || 'no findings')}">
      <b>${event.verdict === 'ok' ? 'OK' : event.verdict === 'warn' ? 'WARN' : 'FAIL'}</b><span>${event.message_number === null ? '' : `#${event.message_number} `}${escapeHtml(event.summary)}</span>
      ${event.reasons.map((reason) => `<small>${escapeHtml(reason)}</small>`).join('')}</div>`).join('');
  return `<section class="wbs-mod ir-mod scte-mod scte-rx" data-rack-units="4" style="--rack-units:4" data-card="SCTE Receiver" aria-label="M5041R SCTE receiver" title="M5041R: reads SCTE 104 triggers and judges them">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5041R</span></div>
    <div class="wbs-mod-grp${idle}"><div class="scte-row">${lamp(receiver.error ? 'bad' : live ? 'lit' : '', receiver.error || (live ? 'packets come' : 'no packets'))}
      ${key(receiver.enable, 'data-scte-rx="enable"', 'RECEIVE', receiver.enable ? 'Leave the stream' : 'Join the stream and judge each SCTE 104 packet', !scte.online)}
      <input class="scte-address" data-scte-address value="${escapeHtml(receiver.group ? `${receiver.group}:${receiver.port}` : '')}" aria-label="Group and port" title="The stream: group:port (this Tap's own generator is the default)" placeholder="GROUP:PORT"/>
      ${key(false, 'data-scte-rx="clear"', 'CLEAR', 'Forget the log and the counts', !scte.online)}</div></div>
    <div class="wbs-mod-grp${idle} scte-counts">
      <span title="SCTE 104 messages judged (repeats not counted)">MESSAGES <b>${receiver.messages}</b></span><span title="Repeats of a message just judged">REPEATS <b>${receiver.repeats}</b></span>
      <span class="scte-ok" title="Messages with no finding">OK <b>${receiver.ok}</b></span><span class="scte-warn" title="Messages with a warning">WARN <b>${receiver.warnings}</b></span><span class="scte-fail" title="Messages with a fault">FAIL <b>${receiver.faults}</b></span>
      <span class="${receiver.sequence_gaps ? 'scte-fail' : ''}" title="RTP sequence gaps: packets lost">GAPS <b>${receiver.sequence_gaps}</b></span></div>
    <div class="wbs-mod-grp${idle}"><div class="scte-state${open ? ' scte-break' : ''}" data-scte-break><span>${clock}</span><i style="width:${share.toFixed(0)}%"></i></div></div>
    <div class="wbs-mod-grp scte-events${idle}" aria-label="Judged messages">${rows || `<div class="scte-none">${receiver.enable ? 'WAITING FOR A TRIGGER' : 'PRESS RECEIVE'}</div>`}</div>
    <div class="wbs-mod-does">SCTE RECEIVER</div></section>`;
}

/** The view of the SCTE bucket. Why: the XTM (src/app.ts) mounts it on its own page. */
export class ScteView {
  constructor(private host: HTMLElement) {}

  build(): this {
    this.host.dataset.rackAlign = 'centre';
    scte.onChange(() => this.render());
    scte.watch(this.host);
    this.render();
    this.host.addEventListener('click', (clickEvent) => this.click(clickEvent));
    this.host.addEventListener('change', (changeEvent) => this.change(changeEvent));
    registerApiHover((element) => this.apiOf(element));
    return this;
  }

  private render(): void {
    if (this.host.contains(document.activeElement) && document.activeElement?.matches('input, select')) return;
    patchRack(this.host, `<div class="wbs-bay ir-bay scte-bay">${spliceHtml()}${signalHtml()}${breaksHtml()}${receiverHtml()}</div>`);
  }

  private click(clickEvent: Event): void {
    const target = (clickEvent.target as HTMLElement).closest<HTMLElement>('button');
    if (!target || (target as HTMLButtonElement).disabled) return;
    const splice = target.dataset.scteSplice;
    if (splice) {
      scte.set({ generator: { splice: { action: splice, duration_seconds: choice.breakSeconds, pre_roll_milliseconds: choice.preRoll, auto_return: choice.autoReturn } } });
      return;
    }
    if (target.dataset.scteToggle === 'autoReturn') { choice.autoReturn = !choice.autoReturn; this.render(); return; }
    const type = target.dataset.scteType;
    if (type) choice.typeIdentifier = Number(type);
    const signal = type ? 'send' : target.dataset.scteSignal;
    if (signal) {
      scte.set({ generator: { segment: { type_identifier: choice.typeIdentifier, duration_seconds: choice.signalSeconds, upid: choice.upid, cancel: signal === 'cancel', pre_roll_milliseconds: choice.preRoll } } });
      this.render();
      return;
    }
    if (target.dataset.scteSequencer) { scte.set({ generator: { sequencer: { enable: !scte.reply.generator.sequencer.enable } } }); return; }
    if (target.dataset.scteHeartbeat) { scte.set({ generator: { heartbeat: !scte.reply.generator.heartbeat } }); return; }
    const rx = target.dataset.scteRx;
    if (rx === 'enable') scte.set({ receiver: { enable: !scte.reply.receiver.enable } });
    if (rx === 'clear') scte.set({ receiver: { clear: true } });
  }

  private change(changeEvent: Event): void {
    const target = changeEvent.target as HTMLInputElement | HTMLSelectElement;
    const name = target.dataset.scteChoice as keyof typeof choice | undefined;
    if (name) { (choice[name] as number) = Number(target.value); return; }
    if (target.dataset.scteText === 'upid') { choice.upid = target.value; return; }
    const sequence = target.dataset.scteSequence;
    if (sequence) { scte.set({ generator: { sequencer: { [sequence]: Number(target.value) } } }); return; }
    if (target.dataset.scteAddress !== undefined) {
      const [group, port] = target.value.trim().split(':');
      scte.set({ receiver: { group, ...(port ? { port: Number(port) } : {}), enable: true } });
    }
  }

  /** What the API hover shows for an element of the face. */
  private apiOf(element: Element): ApiTarget | null {
    if (!element.closest('.scte-mod')) return null;
    const does = 'SCTE 104 triggers over ST 2110-40 ancillary data (DID 41 / SDID 07): generators and a receiver that judges each trigger';
    const module = element.closest('.scte-mod')?.getAttribute('aria-label') ?? 'SCTE';
    const control = element.closest('button, select, input')?.textContent?.trim() || element.getAttribute('aria-label') || 'SCTE';
    return { module, does, control, value: '', range: 'see body', method: 'POST', path: '/api/scte', body: { generator: { splice: { action: 'cue_out', duration_seconds: choice.breakSeconds, pre_roll_milliseconds: choice.preRoll, auto_return: choice.autoReturn } } } };
  }
}
