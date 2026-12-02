// Group-scoped HTTPS Maven repositories for Android builds (LLP 1133.001 D9, LLP 1030.003 D8, #2720).
import { test, expect } from 'bun:test';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { resolve } from 'node:path';
import {
  mavenRepositories,
  mavenRepositoryProblems,
  mavenRepositoryProvenance,
  normalizeMavenRepoUrl,
  RESERVED_MAVEN_GROUPS,
} from './android-maven.mjs';
import { androidJavaEnv, mavenGraph } from './agent-android.mjs';
import { readManifest } from './app.mjs';

const ROOT = resolve(import.meta.dir, '..');
const ANDROID = resolve(ROOT, 'host/android');

test('normalizeMavenRepoUrl enforces https without credentials, query, fragment, or whitespace', () => {
  expect(normalizeMavenRepoUrl('https://api.mapbox.com/downloads/v2/releases/maven/')).toBe(
    'https://api.mapbox.com/downloads/v2/releases/maven',
  );
  expect(normalizeMavenRepoUrl('https://repo.example.com')).toBe('https://repo.example.com');
  for (const bad of [
    '',
    'http://api.mapbox.com/maven',
    'file:///tmp/maven',
    'https://user:pass@api.mapbox.com/maven',
    'https://user@api.mapbox.com/maven',
    'https://@api.mapbox.com/maven',
    'https://api.mapbox.com/maven?token=abc',
    'https://api.mapbox.com/maven?',
    'https://api.mapbox.com/maven#frag',
    'https://api.mapbox.com/maven#',
    'https://api.mapbox.com/maven with spaces',
    'https://api.mapbox.com/maven\n',
    'not a url',
  ]) {
    expect(normalizeMavenRepoUrl(bad)).toBeNull();
  }
});

test('mavenRepositoryProblems validates group syntax, reserved denylist (bidirectional), and cross-URL overlaps', () => {
  expect(
    mavenRepositoryProblems([
      { url: 'https://api.mapbox.com/downloads/v2/releases/maven', groups: ['com.mapbox.maps', 'com.mapbox.*'] },
      { url: 'https://maven.example.org/releases', groups: ['com.google.firebase', 'org.example.sdk'] },
    ]),
  ).toEqual([]);

  // Invalid group patterns: wildcards too broad, single-segment prefixes, regex, empty
  for (const badGroup of ['', '*', 'com', 'com.*', 'com.mapbox.**', 'com\\.mapbox.*', 'com.mapbox.maps*', '.com.foo', 'com..foo']) {
    expect(mavenRepositoryProblems([{ url: 'https://repo.example.com', groups: [badGroup] }]).length).toBeGreaterThan(0);
  }
  expect(mavenRepositoryProblems([{ url: 'https://repo.example.com', groups: [] }]).length).toBeGreaterThan(0);

  // Reserved platform/host denylist (exact, subgroup, and super-prefix like "com.google.*")
  for (const reserved of [
    ...RESERVED_MAVEN_GROUPS.map(g => `${g}.*`),
    'androidx.camera',
    'dev.exact.canvas',
    'com.android.tools',
    'com.google.android.gms',
    'com.google.*',
    'org.jetbrains.*',
    'org.jetbrains.kotlin.stdlib',
    'org.jetbrains.kotlinx.coroutines',
    'junit.framework',
    'org.robolectric.shadows',
  ]) {
    const problems = mavenRepositoryProblems([{ url: 'https://repo.example.com', groups: [reserved] }]);
    expect(problems.length).toBeGreaterThan(0);
  }

  // Distinct URLs with overlapping groups are refused
  expect(
    mavenRepositoryProblems([
      { url: 'https://a.example.com/maven', groups: ['com.mapbox.*'] },
      { url: 'https://b.example.com/maven', groups: ['com.mapbox.maps'] },
    ]).some(p => p.includes('overlaps')),
  ).toBe(true);
});

test('mavenRepositories merges app and package repos, rejects cross-source overlap and empty maven', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-maven-repos-'));
  try {
    const app = repos => ({ dir, manifest: { host: { android: { mavenRepositories: repos } } } });
    const bound = [
      {
        extension: 'maps',
        mavenSource: resolve(dir, 'pkg/android/exact.json'),
        mavenRepositories: [{ url: 'https://api.mapbox.com/downloads/v2/releases/maven/', groups: ['com.mapbox.common'] }],
      },
    ];
    // Same canonical URL merges and sorts groups
    expect(
      mavenRepositories(
        app([{ url: 'https://api.mapbox.com/downloads/v2/releases/maven', groups: ['com.mapbox.maps'] }]),
        bound,
        ['com.mapbox.maps:android-ndk27:11.36.0'],
      ),
    ).toEqual([
      { url: 'https://api.mapbox.com/downloads/v2/releases/maven', groups: ['com.mapbox.common', 'com.mapbox.maps'] },
    ]);

    // Empty maven coordinates refuses non-empty repositories
    expect(() =>
      mavenRepositories(
        app([{ url: 'https://api.mapbox.com/downloads/v2/releases/maven', groups: ['com.mapbox.*'] }]),
        [],
        [],
      ),
    ).toThrow(/requires at least one pinned coordinate/);

    // Overlap between app.json and package exact.json pointing to different URLs is refused
    expect(() =>
      mavenRepositories(
        app([{ url: 'https://mirror.example.com/maven', groups: ['com.mapbox.*'] }]),
        bound,
        ['com.mapbox.maps:android-ndk27:11.36.0'],
      ),
    ).toThrow(/overlap/i);

    expect(
      mavenRepositoryProvenance([
        { url: 'https://api.mapbox.com/downloads/v2/releases/maven', groups: ['com.mapbox.*'] },
      ]),
    ).toContain('https://api.mapbox.com/downloads/v2/releases/maven');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('readManifest validates host.android.mavenRepositories against schema and semantic rules', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-manifest-maven-repos-'));
  try {
    const read = repos => {
      writeFileSync(
        resolve(dir, 'app.json'),
        JSON.stringify({
          name: 'Maps',
          app: { id: 'dev.exact.maps', name: 'Maps' },
          host: { android: { maven: ['com.mapbox.maps:android-ndk27:11.36.0'], mavenRepositories: repos } },
        }),
      );
      return readManifest(dir, 'maps');
    };
    const valid = [{ url: 'https://api.mapbox.com/downloads/v2/releases/maven', groups: ['com.mapbox.*'] }];
    expect(read(valid).host.android.mavenRepositories).toEqual(valid);
    expect(() => read(['https://api.mapbox.com/downloads/v2/releases/maven'])).toThrow(/mavenRepositories/);
    expect(() => read([{ url: 'http://api.mapbox.com/maven', groups: ['com.mapbox.*'] }])).toThrow(/mavenRepositories/);
    expect(() => read([{ url: 'https://api.mapbox.com/maven', groups: ['com.google.*'] }])).toThrow(/reserved/);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('mavenGraph passes -PmavenRepositories when repositories are declared', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-maven-graph-'));
  try {
    const repos = [{ url: 'https://api.mapbox.com/downloads/v2/releases/maven', groups: ['com.mapbox.*'] }];
    const graph = mavenGraph({ dir, name: 'maps' }, false, ['com.mapbox.maps:android-ndk27:11.36.0'], process.env, repos);
    try {
      expect(graph.args).toContain(`-PmavenRepositories=${JSON.stringify(repos)}`);
    } finally {
      graph.done();
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

const javaEnv = androidJavaEnv(process.env);
const gradleTest = javaEnv ? test : test.skip;

gradleTest('host/android/settings.gradle.kts validates -PmavenRepositories and registers scoped HTTPS repos', () => {
  const dir = mkdtempSync(resolve(tmpdir(), 'exact-gradle-repos-'));
  const gradlew = resolve(ANDROID, process.platform === 'win32' ? 'gradlew.bat' : 'gradlew');
  const runSettings = extraArgs =>
    spawnSync(gradlew, ['--no-daemon', '--no-watch-fs', 'help', '--project-cache-dir', resolve(dir, 'cache'), ...extraArgs], {
      cwd: ANDROID,
      env: { ...javaEnv },
      encoding: 'utf8',
    });
  try {
    // Valid scoped HTTPS repository with -Pmaven configures cleanly.
    const valid = JSON.stringify([
      { url: 'https://api.mapbox.com/downloads/v2/releases/maven', groups: ['com.mapbox.maps', 'com.mapbox.*'] },
    ]);
    const ok = runSettings(['-Pmaven=com.mapbox.maps:android-ndk27:11.36.0', `-PmavenRepositories=${valid}`]);
    expect(ok.status, ok.stderr).toBe(0);

    // Rejected directly by settings.gradle.kts: missing -Pmaven, HTTP URL, reserved super-prefix, overlap.
    for (const [args, pattern] of [
      [[`-PmavenRepositories=${valid}`], /requires at least one pinned coordinate/],
      [
        ['-Pmaven=com.mapbox.maps:android-ndk27:11.36.0', `-PmavenRepositories=${JSON.stringify([{ url: 'http://api.mapbox.com/maven', groups: ['com.mapbox.*'] }])}`],
        /https:\/\//,
      ],
      [
        ['-Pmaven=com.mapbox.maps:android-ndk27:11.36.0', `-PmavenRepositories=${JSON.stringify([{ url: 'https://repo.example.com', groups: ['com.google.*'] }])}`],
        /overlaps reserved group/,
      ],
      [
        [
          '-Pmaven=com.mapbox.maps:android-ndk27:11.36.0',
          `-PmavenRepositories=${JSON.stringify([
            { url: 'https://a.example.com/maven', groups: ['com.mapbox.*'] },
            { url: 'https://b.example.com/maven', groups: ['com.mapbox.maps'] },
          ])}`,
        ],
        /overlaps/,
      ],
    ]) {
      const bad = runSettings(args);
      expect(bad.status).not.toBe(0);
      expect(`${bad.stdout}\n${bad.stderr}`).toMatch(pattern);
    }
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}, 120000);
