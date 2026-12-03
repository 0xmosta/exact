// The agent's repeatable random stream: ChaCha20 (RFC 8439 §2.3) keyed by
// the seed's eight little-endian bytes and 24 zeros, the executor's label as
// the zero-padded nonce, the block counter from 0; each draw takes the next
// bytes. `exact_data::crypto::AgentStream` is the same stream in Rust.
export function agentStream(seed, label) {
  const state = new Uint32Array(16), block = new Uint8Array(64), nonce = new Uint8Array(12);
  state.set([0x61707865, 0x3320646e, 0x79622d32, 0x6b206574]);
  state[4] = seed % 0x100000000; state[5] = Math.floor(seed / 0x100000000);
  nonce.set(new TextEncoder().encode(label).subarray(0, 12));
  const view = new DataView(nonce.buffer);
  for (let i = 0; i < 3; i++) state[13 + i] = view.getUint32(i * 4, true);
  let used = 64;
  const x = new Uint32Array(16), out = new DataView(block.buffer);
  const quarter = (a, b, c, d) => {
    x[a] += x[b]; x[d] ^= x[a]; x[d] = x[d] << 16 | x[d] >>> 16;
    x[c] += x[d]; x[b] ^= x[c]; x[b] = x[b] << 12 | x[b] >>> 20;
    x[a] += x[b]; x[d] ^= x[a]; x[d] = x[d] << 8 | x[d] >>> 24;
    x[c] += x[d]; x[b] ^= x[c]; x[b] = x[b] << 7 | x[b] >>> 25;
  };
  const next = () => {
    x.set(state);
    for (let i = 0; i < 10; i++) {
      quarter(0, 4, 8, 12); quarter(1, 5, 9, 13); quarter(2, 6, 10, 14); quarter(3, 7, 11, 15);
      quarter(0, 5, 10, 15); quarter(1, 6, 11, 12); quarter(2, 7, 8, 13); quarter(3, 4, 9, 14);
    }
    for (let i = 0; i < 16; i++) out.setUint32(i * 4, (x[i] + state[i]) >>> 0, true);
    state[12]++;
    used = 0;
  };
  return (n) => {
    const bytes = new Uint8Array(n);
    for (let i = 0; i < n; i++) { if (used === 64) next(); bytes[i] = block[used++]; }
    return bytes;
  };
}
