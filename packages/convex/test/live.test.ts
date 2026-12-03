import { afterEach, expect, test } from 'bun:test';
import { convex } from '../index.ts';

const realFetch = globalThis.fetch;
afterEach(() => { globalThis.fetch = realFetch; });

const functions = {
  getFunctionName: (r: any) => String(r),
  convexToJson: (v: any) => v,
  jsonToConvex: (v: any) => v,
};

function captureStream() {
  let map: ((event: any, socket?: any) => any) | undefined;
  globalThis.fetch = ((_url: any, init: any) => {
    map = init.exactStream;
    return Promise.resolve({} as any);
  }) as any;
  const client = convex('https://example.convex.cloud', functions);
  void client.live();
  if (!map) throw new Error('exactStream was not registered');
  return map;
}

test('permanent refusals mark the connection failed while post-open transient refusals mark it closed', () => {
  const denied = captureStream();
  expect(denied({ type: 'error', kind: 'Refused', message: 'origin outside grants' }).status).toBe('failed');

  const over = captureStream();
  over({ type: 'open', data: '' }, { send() {}, close() {} });
  const ceiling = over({ type: 'error', kind: 'Refused', message: 'a message exceeds the response ceiling' });
  expect(ceiling.status).toBe('failed');
  expect(ceiling.error).toContain('raise maxMessageBytes');

  const quota = captureStream();
  quota({ type: 'open', data: '' }, { send() {}, close() {} });
  expect(quota({ type: 'bufferedamountlow', data: '', bufferedAmount: 0 }).status).toBe('open');
  expect(quota({ type: 'error', kind: 'Refused', message: 'QuotaExceededError: socket buffer exceeds 1 MiB' }).status).toBe('closed');

  const discarded = captureStream();
  discarded({ type: 'open', data: '' }, { send() {}, close() {} });
  expect(discarded({ type: 'error', kind: 'Refused', message: 'source failed' }).status).toBe('closed');
});
