/** One millisecond per source mutation request, counted once across data continuations.
 * Action arguments retain their atomic snapshot; the next action sees the advanced clock. */
export function testMutationClock() {
  let cursor=0, state;
  return {
    get state() { return state; },
    reset() { cursor=0; state=undefined; },
    async advance(s, observe) {
      let total=0, delta=0;
      for(let round=0;round<=16;round++) {
        state=await s.state();
        if (observe) await observe(state, delta);
        const requests=state.mutationRequests;
        if (!Number.isSafeInteger(requests) || requests<cursor) throw new Error('test clock: driver did not return a monotonic mutation request count');
        const mutations=requests-cursor;
        cursor=requests;
        if (!mutations) return total;
        if (round === 16) throw new Error('test clock: mutations kept issuing requests across 16 automatic clock steps');
        total+=mutations;
        delta=mutations;
        await s.clock('+'+mutations);
      }
    },
  };
}
