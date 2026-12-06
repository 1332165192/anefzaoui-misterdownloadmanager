// One issue per signature: opened by the first report, its table kept up to date by later ones, a
// comment only for something new (a version, a system, a stack), reopened when an issue closed as
// fixed is seen again in a newer version. Everything in an issue is written here, from the
// checked fields only.

import { KINDS, osLabel, rendererLabel } from './validate.js';
import { compareVersions } from './version.js';

export async function sha256hex(s) {
  const d = await crypto.subtle.digest('SHA-256', new TextEncoder().encode(s));
  return [...new Uint8Array(d)].map((b) => b.toString(16).padStart(2, '0')).join('');
}

export const marker = (hash) => `mdm-crash-signature:${hash.slice(0, 32)}`;

const PLATFORM_LABEL = { Windows: 'Windows', Linux: 'Linux', macOS: 'macOS', Android: 'Android' };

export function labelsFor(report) {
  return ['bug', 'automatic report', KINDS[report.kind].label, PLATFORM_LABEL[report.os]];
}

export function titleFor(report) {
  return `[${KINDS[report.kind].title}] ${report.signature}`.slice(0, 250);
}

/** A stack as the issue shows it. */
export function renderStack(frames) {
  if (!frames.length) return '(no stack: the report came without one)';
  return frames
    .slice(0, 40)
    .map((f, i) => {
      const n = String(i).padStart(3, ' ');
      return f.function ? `${n}: ${f.function}` : `${n}: ${f.module} + 0x${f.offset.toString(16)}`;
    })
    .join('\n');
}

/** What makes two stacks "the same" across versions: the functions, not their addresses. */
export async function stackHash(frames) {
  const shape = frames.map((f) => (f.function ? f.function : f.own ? `${f.module}:?` : f.module)).join('|');
  return (await sha256hex(shape)).slice(0, 16);
}

function counts(map, limit = 10) {
  const entries = Object.entries(map).sort((a, b) => b[1] - a[1] || (a[0] < b[0] ? -1 : 1));
  const shown = entries.slice(0, limit).map(([k, n]) => `${k} (${n})`);
  if (entries.length > limit) shown.push(`and ${entries.length - limit} more`);
  return shown.join(', ');
}

function versionsInOrder(map) {
  return Object.entries(map)
    .sort((a, b) => compareVersions(a[0], b[0]))
    .map(([k, n]) => `${k} (${n})`)
    .join(', ');
}

export function renderBody(rec, env) {
  const where = rec.kind === 'freeze' ? 'the window thread' : 'the thread that crashed';
  const rows = [
    ['Reports', String(rec.count)],
    ['First seen', rec.first.slice(0, 10)],
    ['Last seen', rec.last.slice(0, 10)],
    ['MDM versions', versionsInOrder(rec.versions)],
    ['Systems', counts(rec.systems)],
  ];
  if (Object.keys(rec.renderers).length) rows.push(['Drawing with', counts(rec.renderers)]);
  return [
    `<!-- ${marker(rec.hash)} -->`,
    `**\`${rec.signature}\`**`,
    '',
    `Filed automatically by MDM's crash reporter, with the user's consent. Nothing personal is sent: see [Crash reports](https://github.com/${env.REPO}/blob/main/docs/crash-reports.md). This table is kept up to date by the bot; new versions, systems and stacks are added as comments.`,
    '',
    '| | |',
    '|---|---|',
    ...rows.map(([k, v]) => `| ${k} | ${v} |`),
    '',
    `**Stack** (${where}), first seen in MDM ${rec.firstVersion} on ${rec.firstSystem}:`,
    '```',
    rec.firstStack,
    '```',
  ].join('\n');
}

function today() {
  return new Date().toISOString().slice(0, 10);
}

/**
 * File a checked report. Returns { status: 'filed', issue } or { status: 'held', why }.
 * `frames`: as checkFrames returned them.
 */
export async function file(env, gh, report, frames, now = new Date().toISOString()) {
  const hash = await sha256hex(report.signature);
  const key = `sig:${hash.slice(0, 32)}`;
  const system = osLabel(report.os, report.osVersion, report.arch);
  const renderer = rendererLabel(report.renderer);
  const stack = renderStack(frames);
  const sh = await stackHash(frames);

  let rec = JSON.parse((await env.STATE.get(key)) ?? 'null');
  if (!rec) {
    const found = await gh.findByMarker(marker(hash));
    rec = {
      hash,
      signature: report.signature,
      kind: report.kind,
      issue: found,
      count: 0,
      first: now,
      last: now,
      firstVersion: report.version,
      firstSystem: system,
      firstStack: stack,
      versions: {},
      systems: {},
      renderers: {},
      stacks: [],
      fixed: null,
    };
  }

  const news = [];
  if (rec.count > 0 || rec.issue) {
    if (!(report.version in rec.versions)) news.push(`MDM ${report.version}`);
    if (!(system in rec.systems)) news.push(system);
    if (!rec.stacks.includes(sh)) news.push('a different stack');
  }
  rec.count += 1;
  rec.last = now;
  rec.versions[report.version] = (rec.versions[report.version] ?? 0) + 1;
  rec.systems[system] = (rec.systems[system] ?? 0) + 1;
  if (renderer) rec.renderers[renderer] = (rec.renderers[renderer] ?? 0) + 1;
  if (!rec.stacks.includes(sh) && rec.stacks.length < 50) rec.stacks.push(sh);

  if (!rec.issue) {
    const capKey = `cap:${today()}`;
    const made = Number((await env.STATE.get(capKey)) ?? '0');
    if (made >= Number(env.MAX_NEW_ISSUES_PER_DAY ?? 20)) {
      await env.STATE.put(`held:${report.id}`, JSON.stringify({ why: 'daily cap', report, now }), {
        expirationTtl: 30 * 86400,
      });
      return { status: 'held', why: 'daily cap' };
    }
    await env.STATE.put(capKey, String(made + 1), { expirationTtl: 2 * 86400 });
    const issue = await gh.createIssue(titleFor(report), renderBody(rec, env), labelsFor(report));
    rec.issue = issue.number;
    await env.STATE.put(key, JSON.stringify(rec));
    return { status: 'filed', issue: rec.issue, opened: true };
  }

  const issue = await gh.getIssue(rec.issue);
  const fields = { body: renderBody(rec, env) };
  let reopened = false;
  if (issue.state === 'closed' && issue.state_reason === 'completed') {
    if (!rec.fixed || rec.fixed.closedAt !== issue.closed_at) {
      rec.fixed = { closedAt: issue.closed_at, version: null };
    }
    if (!rec.fixed.version) rec.fixed.version = await gh.releaseAfter(issue.closed_at);
    // Fixed in a release since: seen again in a newer one reopens it. No release since the fix
    // yet: every version reporting it is older than the fix, so it's only counted.
    if (rec.fixed.version && compareVersions(report.version, rec.fixed.version) > 0) {
      fields.state = 'open';
      reopened = true;
    }
  }
  // Labels a maintainer removed stay removed: only a new issue gets them.
  await gh.updateIssue(rec.issue, fields);
  if (reopened) {
    await gh.comment(
      rec.issue,
      `Seen again in MDM ${report.version} on ${system}, after the fix in ${rec.fixed.version}: reopened.\n\n\`\`\`\n${stack}\n\`\`\``,
    );
    rec.fixed = null;
  } else if (news.length && issue.state === 'open') {
    const parts = [`New for this problem: ${news.join(', ')}.`];
    if (news.includes('a different stack')) parts.push('', '```', stack, '```');
    else parts.push('', `Seen in MDM ${report.version} on ${system}.`);
    await gh.comment(rec.issue, parts.join('\n'));
  }
  await env.STATE.put(key, JSON.stringify(rec));
  return { status: 'filed', issue: rec.issue, reopened };
}
