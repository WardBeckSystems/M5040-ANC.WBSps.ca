/*! Copyright (c) 2016 Tony Kuzub, contributor and maintainer (i@like.audio). Licensed under the Apache License, Version 2.0 (http://www.apache.org/licenses/LICENSE-2.0). Ward-Beck Systems is a trademark (Ward-Beck.com - Ward-Beck.ca). */
/**
 * The state of the M5040C closed captioner: the poll of GET /api/captions and the POSTs. The Ward-Beck Audio Tap runs
 * it (rust/captions in this repository): speech to text, each row a timed ANC (ancillary data) record.
 *
 * Why a separate file: two parts of the XTM (Ward-Beck XTM console) read it, the M5040C face (captions-face.ts) and the overlay of the
 * loudness chart (SUB MODULE - Loudness.WBSps.ca/web/dbfs/caption-marks.ts). One poll serves both, and only while one of them shows:
 * twice a second while the captioner is on, each 4 seconds while it is off.
 */
import { isShown } from '../../src/modules/visible-loop';
import { tapBase } from '../../src/core/tap-base';
import type { Captions, CaptionRow, CaptionsPost } from './api-types';

/** The time between two polls: the captioner on, off, and no Tap (or a Tap without it), in milliseconds. */
const ON_MILLISECONDS = 500, OFF_MILLISECONDS = 4000, GONE_MILLISECONDS = 15000;

/** A row with the time when this page first saw its reception. Why: the overlay fades it in from then. */
export interface SeenRow extends CaptionRow { seenMs: number }

/** The last reply of the Tap, the poll and the listeners. */
class CaptionState {
  c: Captions | null = null;
  /** The rows received as ANC (all rows when this Tap has no MXL (Media eXchange Layer) library), oldest first. */
  received: SeenRow[] = [];
  /** The Tap clock minus the browser clock, in milliseconds. */
  private skewMs = 0;
  private seen = new Map<number, number>();
  private shownBy: Element[] = [];
  private listeners = new Set<() => void>();
  private shape = '';
  private timer = 0;
  private first = true;

  /** Adds a listener for a change of the state; gives the function that removes it. */
  onChange(listener: () => void): () => void { this.listeners.add(listener); return () => this.listeners.delete(listener); }

  /** Polls while `el` shows ("lazy off screen"). */
  watch(element: Element): void {
    this.shownBy.push(element);
    if (!this.timer) void this.tick();
  }

  /** One turn of the poll, and the next one. */
  private async tick(): Promise<void> {
    const on = this.shownBy.some((element) => isShown(element));
    if (on) await this.poll();
    this.timer = window.setTimeout(() => void this.tick(), !on || this.c?.enable ? ON_MILLISECONDS : this.c ? OFF_MILLISECONDS : GONE_MILLISECONDS);
  }

  /** Gets GET /api/captions once. */
  async poll(): Promise<void> {
    try {
      const response = await fetch(`${tapBase()}/api/captions`, { cache: 'no-store' });
      if (!response.ok) throw new Error(String(response.status));
      this.take(await response.json());
    } catch {
      if (this.c) { this.c = null; this.received = []; this.shape = ''; this.emit(); }
    }
  }

  /** Takes a reply. Why: the poll and each POST give one. */
  private take(reply: Captions): void {
    const now = Date.now();
    this.c = reply;
    this.skewMs = reply.now_ms - now;
    const rows = reply.rows.filter((row) => row.heard > 0 || !reply.mxl);
    const seen = new Map<number, number>();
    // A row that was there before this page looked is not new: it does not fade in.
    for (const row of rows) seen.set(row.seq, this.seen.get(row.seq) ?? (this.first ? 0 : now));
    this.first = false;
    this.seen = seen;
    this.received = rows.map((row) => ({ ...row, seenMs: seen.get(row.seq)! }));
    const { now_ms: _nowMilliseconds, ...rest } = reply;
    const shape = JSON.stringify(rest);
    if (shape !== this.shape) { this.shape = shape; this.emit(); }
  }

  /** Calls each listener. */
  private emit(): void { this.listeners.forEach((listener) => listener()); }

  /** Gives a time of the Tap (unix seconds) on the browser's clock, in milliseconds. Why: the chart places a row with it. */
  localMs(at: number): number { return at * 1000 - this.skewMs; }

  /** Sends a change; the face shows it when the Tap answers. Gives the error text, or ''. */
  async set(change: CaptionsPost): Promise<string> {
    try {
      const response = await fetch(`${tapBase()}/api/captions`, { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(change) });
      const reply = await response.json();
      if (!response.ok || !Array.isArray(reply.rows)) return String(reply.error ?? response.status);
      this.take(reply);
      window.clearTimeout(this.timer);
      this.timer = window.setTimeout(() => void this.tick(), ON_MILLISECONDS);
      return '';
    } catch { return 'NO TAP'; }
  }
}

/** The one state of the captioner. */
export const captions = new CaptionState();
