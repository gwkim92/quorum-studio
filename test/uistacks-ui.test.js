import assert from 'node:assert/strict';
import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { computeRingMetrics, deriveGenerationStages, normalizeStatusKind } from '../public/uistacks-ui.js';
import { RECOMMENDED_MCP_PRESETS, validateMcpServer } from '../lib/mcp-registry.js';
import { loadProjectContext } from '../lib/project-memory.js';

test('normalizeStatusKind maps Quorum statuses into distinct glyph categories', () => {
  assert.equal(normalizeStatusKind('done'), 'done');
  assert.equal(normalizeStatusKind('running'), 'running');
  assert.equal(normalizeStatusKind('stopping'), 'running');
  assert.equal(normalizeStatusKind('error'), 'failed');
  assert.equal(normalizeStatusKind('failed'), 'failed');
  assert.equal(normalizeStatusKind('approval'), 'approval');
  assert.equal(normalizeStatusKind('blocked'), 'review');
  assert.equal(normalizeStatusKind('partial'), 'review');
  assert.equal(normalizeStatusKind('stopped'), 'stopped');
  assert.equal(normalizeStatusKind('queued'), 'queued');
  assert.equal(normalizeStatusKind(''), 'queued');
});

test('deriveGenerationStages tracks Quorum 5-stage workflow progression', () => {
  const initial = deriveGenerationStages({ active: true });
  assert.equal(initial.length, 5);
  assert.deepEqual(initial.map(s => s.state), ['active', 'pending', 'pending', 'pending', 'pending']);

  const working = deriveGenerationStages({
    run: { status: 'running', stage: '나눠서 작업 중' },
    tasks: [{ status: 'running' }, { status: 'queued' }],
    active: true,
  });
  assert.deepEqual(working.map(s => s.state), ['done', 'active', 'pending', 'pending', 'pending']);

  const verifying = deriveGenerationStages({
    run: { status: 'running', stage: '자동 검증 실행 중' },
    tasks: [{ status: 'done' }],
    active: true,
  });
  assert.deepEqual(verifying.map(s => s.state), ['done', 'done', 'active', 'pending', 'pending']);

  const reviewing = deriveGenerationStages({
    run: { status: 'running', stage: '교차 리뷰 진행 중' },
    active: true,
  });
  assert.deepEqual(reviewing.map(s => s.state), ['done', 'done', 'done', 'active', 'pending']);

  const finished = deriveGenerationStages({
    run: { status: 'done', stage: '완료' },
    active: true,
  });
  assert.deepEqual(finished.map(s => s.state), ['done', 'done', 'done', 'done', 'done']);

  const errored = deriveGenerationStages({
    run: { status: 'error', stage: '검증 실패' },
    active: true,
  });
  assert.equal(errored[2].state, 'failed');
});

test('computeRingMetrics clamps percent and computes accurate SVG circumference geometry', () => {
  const half = computeRingMetrics(50, 34, 4);
  assert.equal(half.r, 15);
  assert.equal(half.percent, 50);
  assert.ok(Math.abs(half.dashoffset - half.circumference / 2) < 0.05);

  const clampedHigh = computeRingMetrics(140, 30, 3);
  assert.equal(clampedHigh.percent, 100);
  assert.equal(clampedHigh.dashoffset, 0);

  const clampedLow = computeRingMetrics(-12, 30, 3);
  assert.equal(clampedLow.percent, 0);
  assert.equal(clampedLow.dashoffset, clampedLow.circumference);
});

test('UI Stacks client modules uphold strict CSP (zero innerHTML, zero inline style)', () => {
  const files = [
    '../public/uistacks-ui.js',
    '../public/sidebar-ui.js',
    '../public/needs-you-ui.js',
    '../public/quota-ui.js',
    '../public/code-ui.js',
    '../public/mcp-ui.js',
    '../public/app.js',
  ];
  for (const rel of files) {
    const src = readFileSync(new URL(rel, import.meta.url), 'utf8');
    assert.doesNotMatch(src, /innerHTML/, `${rel} must never use innerHTML`);
    assert.doesNotMatch(src, /\.style\.[a-zA-Z]+|setAttribute\(\s*['"]style['"]|style=/, `${rel} must never use inline style`);
  }
  const html = readFileSync(new URL('../public/index.html', import.meta.url), 'utf8');
  assert.doesNotMatch(html, /\sstyle="/, 'index.html must not contain inline style attributes');
});

test('RECOMMENDED_MCP_PRESETS exposes free no-key uistacks HTTP MCP', () => {
  const uistacks = RECOMMENDED_MCP_PRESETS.find(item => item.name === 'uistacks');
  assert.ok(uistacks, 'uistacks preset should exist');
  assert.equal(uistacks.transport, 'http');
  assert.equal(uistacks.url, 'https://uistacks.dev/mcp');
  assert.equal(uistacks.free, true);
  const validated = validateMcpServer(uistacks);
  assert.equal(validated.url, 'https://uistacks.dev/mcp');
});

test('loadProjectContext auto-activates uistacks skill for React/Tailwind UI prompts', async () => {
  const root = mkdtempSync(join(tmpdir(), 'quorum-uistacks-skill-'));
  const workspace = join(root, 'app');
  const globalSkills = join(root, 'skills');
  mkdirSync(workspace, { recursive: true });
  mkdirSync(join(globalSkills, 'uistacks'), { recursive: true });
  writeFileSync(join(globalSkills, 'uistacks', 'SKILL.md'), '---\nname: uistacks\ndescription: Free UI Stacks components\n---\nUse uistacks MIT components.', 'utf8');

  try {
    const loaded = await loadProjectContext(
      workspace,
      'React Tailwind 대시보드 UI 컴포넌트 새로 만들어줘',
      { includeGlobalSkills: true, globalSkillRoots: [globalSkills] },
    );
    assert.ok(loaded.activeSkills.some(s => s.name === 'uistacks'), 'expected uistacks auto-skill activation');
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
});
