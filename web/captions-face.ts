/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * The face of the M5040C ANC (ancillary data) closed captioner, the fourth module of the ANC rack (MOIP (Media over Internet Protocol) → ANC).
 *
 * Why: the user asked for it (user, 2026-12-14: "build a rust audio to closed captions", "voice to text recognition over
 * time"). The other modules of the rack are in index.ts, which draws this one beside them.
 *
 * - INPUT: the MXL (Media eXchange Layer) flow that it listens to (new: the main bus, the sound of the main meters), and its level lamp.
 * - CAPTION: speech to text on or off. SEND: the captions to the network too (ST 2110-40).
 * - MODEL and LANGUAGE: lists. A larger model hears better and works harder.
 * - The state: OFF, DOWNLOAD 42%, LOADING, LISTENING, WRITING, or the fault.
 * - CAPTIONS: the rows of the last five minutes, newest at the foot, each with the time it was said. Lit green when it
 *   came back as ANC. A press on CLEAR takes them away.
 */
import type { ApiTarget } from '../../src/app/api-hover';
import { dotName, setDotName } from '../../src/views/xtm/lib/dot-name';
import { openDotMenu, dotMenuOpenFrom, closeDotMenu, type DotChoice } from '../../src/views/xtm/lib/dot-select';
import { racks } from '../../src/audio/engine/racks';
import { captions } from './captions';
import type { CaptionRow } from './api-types';

/** The characters of a screen, of a time, and of a caption row (a CEA-608 row). */
const SCREEN_COLUMNS = 16, TIME_COLUMNS = 8, ROW_COLUMNS = 32;
/** The main bus: the sound of the main meters, and the INPUT of a new M5040C. */
const MAIN_BUS = 'wbs-flow-master-stereo';
/** The rows that the list keeps in the page. */
const ROWS = 24;
/** The names of the languages. Why: the Tap gives Whisper's codes. */
const LANGUAGE_NAMES: Record<string, string> = { en: 'ENGLISH', fr: 'FRANCAIS', es: 'ESPANOL', de: 'DEUTSCH', it: 'ITALIANO', pt: 'PORTUGUES', nl: 'NEDERLANDS', sv: 'SVENSKA', pl: 'POLSKI', uk: 'UKRAINIAN', ja: 'JAPANESE', zh: 'CHINESE' };

/** Escapes text for HTML (HyperText Markup Language). */
const escapeHtml = (value: unknown): string => String(value ?? '').replace(/[&<>"]/g, (character) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[character]!));
/** The last error of a POST. */
let failed = '';

/** Gives the state in words: [text, colour]. */
function stateText(): [string, 'red' | 'green' | 'yellow'] {
  const reply = captions.c;
  if (!reply) return ['NO TAP', 'red'];
  if (reply.state === 'download') return [`DOWNLOAD ${Math.round(reply.progress * 100)}%`, 'yellow'];
  if (reply.state === 'error') return ['ERROR', 'red'];
  if (reply.enable && !reply.src) return ['PICK AN INPUT', 'yellow'];
  return [reply.state.toUpperCase(), reply.state === 'off' ? 'red' : reply.state === 'loading' ? 'yellow' : 'green'];
}

/** Gives the HTML of one caption row: the time that it was said, and the words. */
const rowHtml = (row: CaptionRow): string => `<div class="anc-log-row acc-row" title="${escapeHtml(`${row.tc} UTC: ${row.text}${row.heard ? ` (received as ANC ${(row.heard - row.end).toFixed(1)} s after its last word)` : ' (not received as ANC)'}`)}">${dotName(row.tc, TIME_COLUMNS, '', row.heard ? 'green' : 'red')}${dotName(row.text, ROW_COLUMNS, '', row.heard ? 'green' : 'red')}</div>`;

/**
 * Draws the rows into the list: a new row comes at the foot, an old one goes from the top, and the others stay.
 * The list follows the newest row, but not while the user looks at the older ones.
 *
 * Why: before, each update built every row again and the module jiggled (user, 2026-12-14: it jiggled each time new
 * information came in). captionsHtml leaves the list empty, so patchRack does not touch the rows.
 */
export function captionsRows(host: HTMLElement): void {
  const log = host.querySelector<HTMLElement>('.acc-log');
  if (!log) return;
  const rows = captions.c?.rows.slice(-ROWS) ?? [];
  const now = rows.map((row) => `${row.seq}|${row.heard > 0}|${row.text}`);
  const elements = Array.from(log.children) as HTMLElement[];
  if (elements.length === Math.max(1, now.length) && (now.length ? now.every((rowKey, index) => elements[index].dataset.accRow === rowKey) : elements[0].dataset.accRow === 'none')) return;
  const foot = log.scrollHeight - log.scrollTop - log.clientHeight < 8;
  const had = new Map(elements.map((element) => [element.dataset.accRow!, element]));
  const keep = new Set(now.length ? now : ['none']);
  for (const element of elements) if (!keep.has(element.dataset.accRow!)) element.remove();
  const make = (rowKey: string, html: string): HTMLElement => {
    const template = document.createElement('template');
    template.innerHTML = html;
    const element = template.content.firstElementChild as HTMLElement;
    element.dataset.accRow = rowKey;
    return element;
  };
  if (!now.length) { if (!had.has('none')) log.append(make('none', dotName('NO CAPTIONS', TIME_COLUMNS + ROW_COLUMNS, '', 'red'))); return; }
  now.forEach((rowKey, index) => {
    const element = had.get(rowKey) ?? make(rowKey, rowHtml(rows[index]));
    if (log.children[index] !== element) log.insertBefore(element, log.children[index] ?? null);
  });
  if (foot || !elements.length) log.scrollTop = log.scrollHeight;
}

/** Gives the HTML of the M5040C. */
export function captionsHtml(): string {
  const reply = captions.c;
  const key = (on: boolean, action: string, label: string, title: string) =>
    `<button type="button" class="wbs-key${on ? ' active' : ''}" data-acc="${action}" aria-pressed="${on}" title="${escapeHtml(title)}">${label}</button>`;
  const hears = !!reply && reply.enable && reply.dbfs > -50;
  const fault = failed || reply?.error || '';
  const live = !!reply && reply.enable && !!reply.src && (reply.state === 'listening' || reply.state === 'writing');
  const [stateWords, ink] = stateText();
  const model = reply?.models.find((candidate) => candidate.size === reply.size);
  const rows = reply?.rows.length ?? 0;
  return `<section class="wbs-mod ir-mod anc-mod anc-acc" data-rack-units="3" style="--rack-units:3" aria-label="M5040C ANC closed captioner">
    <div class="wbs-mod-top"><span>WBS</span><i class="wbs-screw"></i><span>M5040C</span></div>
    <div class="wbs-mod-does">CLOSED CAPTIONS</div>
    <div class="acc-set${reply ? '' : ' ir-idle'}">
      <div class="wbs-mod-grp" data-title="INPUT"><div class="anc-row"><i class="anc-lamp${hears ? ' lit' : ''}" title="${reply ? `${reply.dbfs} dBFS` : ''}"></i>
        <span class="anc-screen" data-acc="src" role="button" tabindex="0" title="${escapeHtml(reply ? `${reply.src_label || reply.src || 'No input'}: click to pick what it listens to` : '')}">${dotName(reply ? reply.src_label || reply.src || 'NO INPUT' : 'NO TAP', SCREEN_COLUMNS, '', hears ? 'green' : 'red')}</span></div></div>
      <div class="wbs-mod-grp" data-title="${stateWords === 'OFF' ? 'SPEECH TO TEXT' : 'WHISPER'}"><div class="anc-row"><i class="anc-lamp${fault ? ' bad' : live ? ' lit' : ''}" title="${escapeHtml(fault || (reply ? `${reply.lag_s} s from the last word to the text${reply.dropped ? `, ${reply.dropped} phrases lost: take a smaller model` : ''}` : ''))}"></i>
        <span data-acc-state>${dotName(fault && reply?.state !== 'download' ? fault : stateWords, SCREEN_COLUMNS, '', fault ? 'red' : ink)}</span></div></div>
      <div class="wbs-mod-grp" data-title="MODEL"><span class="anc-screen" data-acc="size" role="button" tabindex="0" title="A larger model hears better and works harder">${dotName(reply ? `${reply.size} ${model?.here ? '' : `${model?.mb} MB`}`.trim() : ' ', SCREEN_COLUMNS, '', 'red')}</span></div>
      <div class="wbs-mod-grp" data-title="LANGUAGE"><span class="anc-screen" data-acc="lang" role="button" tabindex="0" title="The language that is spoken">${dotName(reply ? LANGUAGE_NAMES[reply.lang] ?? reply.lang : ' ', SCREEN_COLUMNS, '', 'red')}</span></div>
      <div class="wbs-mod-grp"><div class="wbs-keys" style="--wbs-keys:1">${key(!!reply?.enable, 'enable', 'CAPTION', reply?.enable ? 'Writing what is said: press to stop' : `Write what is said, on this machine${model && !model.here ? `. The first time it downloads the model (${model.mb} MB)` : ''}`)}</div></div>
      <div class="wbs-mod-grp"><div class="wbs-keys" style="--wbs-keys:1">${key(!!reply?.send, 'send', 'SEND', reply?.refused || (reply?.send ? `Sending ST 2110-40 to ${reply.dest}: press to stop` : `Send the captions to the network too, ST 2110-40 to ${reply?.dest ?? ''}`))}</div></div>
    </div>
    <div class="wbs-mod-grp anc-log acc-log${reply ? '' : ' ir-idle'}" data-title="CAPTIONS UTC"></div>
    <div class="wbs-mod-grp${reply ? '' : ' ir-idle'}"><div class="wbs-keys" style="--wbs-keys:1"><button type="button" class="wbs-key" data-acc="clear" title="Take the captions away, here and on the loudness chart"${rows ? '' : ' disabled'}>CLEAR</button></div></div>
  </section>`;
}

/** Sends a change and shows its error. */
function send(change: Parameters<typeof captions.set>[0], draw: () => void): void {
  void captions.set(change).then((error) => { failed = error; draw(); });
}

/** Handles a click on the M5040C. Gives true when it was one. */
export function captionsClick(clickEvent: Event, draw: () => void): boolean {
  const control = (clickEvent.target as HTMLElement).closest<HTMLElement>('[data-acc]');
  const reply = captions.c;
  if (!control) return false;
  if (!reply) return true;
  const action = control.dataset.acc!;
  // CAPTION with no INPUT takes the main bus. Why: else it says LISTENING and hears nothing (user, 2026-12-14).
  if (action === 'enable' && !reply.enable && !reply.src) { send({ enable: true, src: MAIN_BUS }, draw); return true; }
  if (action === 'enable' || action === 'send') { send({ [action]: !reply[action] }, draw); return true; }
  if (action === 'clear') { send({ clear: true }, draw); return true; }
  clickEvent.preventDefault();
  if (dotMenuOpenFrom(control)) { closeDotMenu(); return true; }
  let choices: DotChoice[];
  if (action === 'src') {
    choices = [{ value: '', label: 'NO INPUT' }, ...racks.flows.filter((flow) => flow.id !== reply.audio_flow)
      .map((flow) => ({ value: flow.id, label: `${flow.label || flow.id}${flow.channels ? ` (${flow.channels})` : ''}`, title: `${flow.id} · ${flow.rate / 1000} kHz` }))];
  } else if (action === 'size') {
    choices = reply.models.map((model) => ({ value: model.size, label: `${model.size.toUpperCase()} ${model.mb} MB${model.here ? '' : ' DOWNLOAD'}`, title: model.here ? 'On this machine' : 'Downloaded from huggingface.co when CAPTION is on' }));
  } else {
    choices = reply.langs.map((language) => ({ value: language, label: LANGUAGE_NAMES[language] ?? language.toUpperCase() }));
  }
  const now = action === 'src' ? reply.src : action === 'size' ? reply.size : reply.lang;
  openDotMenu(control, choices, now, (value) => send({ [action]: value }, draw), undefined, `M5040C ${action === 'src' ? 'input' : action === 'size' ? 'model' : 'language'}`);
  return true;
}

/** Gives the API (Application Programming Interface) call of an M5040C control, for the API hover. */
export function captionsApi(hovered: HTMLElement): ApiTarget | null {
  const action = hovered.dataset?.acc, reply = captions.c;
  if (!action || !reply) return null;
  const module = 'M5040C ANC closed captioner', does = 'Speech to text on this machine (Whisper): each row an ANC record with the time it was said (DID 50 / SDID 02) and CEA-608 (61 / 01)';
  const to = (control: string, value: string, range: string, body: unknown): ApiTarget => ({ module, does, control, value, range, method: 'POST', path: '/api/captions', body, read: `/api/captions → .${action}` } as ApiTarget);
  if (action === 'enable') return to('CAPTION', String(reply.enable), 'true | false', { enable: !reply.enable });
  if (action === 'send') return to('SEND', String(reply.send), 'true | false', { send: !reply.send });
  if (action === 'src') return to('INPUT', reply.src, 'an MXL flow id; "" nothing', { src: reply.src });
  if (action === 'size') return to('MODEL', reply.size, 'tiny | base | small', { size: reply.size });
  if (action === 'lang') return to('LANGUAGE', reply.lang, reply.langs.join(' | '), { lang: reply.lang });
  return to('CLEAR', `${reply.rows.length} rows`, 'true', { clear: true });
}

/** Writes only what moves between two draws. Why: the DOWNLOAD count goes on while a menu is open. */
export function captionsTick(host: HTMLElement): void {
  const element = host.querySelector('[data-acc-state] .dm-name');
  const [text, ink] = stateText();
  if (element && captions.c?.state === 'download') setDotName(element, text, SCREEN_COLUMNS, ink);
}
