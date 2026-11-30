// Launch-only `prefer platform` plumbing in launch facts, agent URLs, preferGroups, and native-view guards (#2293).
import { test, expect } from 'bun:test';
import { AGENT_PLATFORMS, agentPage, launchEnvironment, launchFacts, unsupportedPlatformView } from './agent-launch.mjs';
import { preferGroups } from './agent-prefer.mjs';

test('launchFacts and launchEnvironment validate and forward prefer platform', () => {
  expect(AGENT_PLATFORMS).toContain('macos');
  expect(AGENT_PLATFORMS.length).toBe(10);

  const facts = launchFacts({ platform: 'macos' });
  expect(facts.platform).toBe('macos');
  expect(launchEnvironment(facts, 'linux').EXACT_AGENT_PLATFORM).toBe('macos');
  expect(launchFacts({ env: launchEnvironment(facts, 'linux') }).platform).toBe('macos');

  const page = agentPage(new URL('http://127.0.0.1:9/'), { facts, storage: 'test', env: {} });
  expect(page.searchParams.get('platform')).toBe('macos');

  expect(() => launchFacts({ platform: 'solaris' })).toThrow(/unknown platform/);
  expect(launchFacts({}).platform).toBeUndefined();
  expect(launchEnvironment(launchFacts({}), 'linux').EXACT_AGENT_PLATFORM).toBeUndefined();
});

test('preferGroups refuses mid-drive prefer platform as launch-only', () => {
  expect(() => preferGroups({ platform: 'macos' })).toThrow(/launch-only/);
});

test('unsupportedPlatformView flags host-gated native views and hatches under mismatched prefer platform', () => {
  const manifest = {
    modules: [
      { tag: 'mac-toolbar', hosts: ['macos'] },
      'shared-view',
    ],
    hatches: {
      'mac-menu': ['macos'],
      'every-host': ['web', 'macos', 'linux'],
    },
  };
  const macToolbar = [{ type: 'NativeView', props: { nativeViewModuleName: 'mac-toolbar' } }];
  const shared = [{ type: 'NativeView', props: { nativeViewModuleName: 'shared-view' } }];
  const macHatch = [{ type: 'View', props: { hatch: 'mac-menu' } }];
  const okHatch = [{ type: 'View', props: { hatch: 'every-host' } }];

  // Matching host: allowed.
  expect(unsupportedPlatformView(macToolbar, manifest, 'macos', 'macos', 2, 'mac bar')).toBeNull();
  // Mismatched host mounting a macos-only native view: fails loudly naming the line and `on macos`.
  const viewErr = unsupportedPlatformView(macToolbar, manifest, 'web', 'macos', 2, 'mac bar');
  expect(viewErr).toContain('line 2');
  expect(viewErr).toContain('mac-toolbar');
  expect(viewErr).toContain('on macos');
  // Shared view on web: allowed; on linux (loads no native modules): refused.
  expect(unsupportedPlatformView(shared, manifest, 'web', 'macos', 2, 'shared')).toBeNull();
  expect(unsupportedPlatformView(shared, manifest, 'linux', 'macos', 2, 'shared')).toContain('shared-view');
  // Host-gated hatch: refused on mismatched host, allowed when host supports it.
  const hatchErr = unsupportedPlatformView(macHatch, manifest, 'web', 'macos', 3, 'mac menu');
  expect(hatchErr).toContain('line 3');
  expect(hatchErr).toContain('mac-menu');
  expect(hatchErr).toContain('on macos');
  expect(unsupportedPlatformView(okHatch, manifest, 'web', 'macos', 3, 'every')).toBeNull();
});
