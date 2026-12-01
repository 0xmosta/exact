type Entry = {
  source_id: number;
  headline: string;
  description: string;
  category: string;
  author: string;
  rank: number;
  available: boolean;
  annotation?: string;
};

const global = globalThis as any;
global.exact = {
  abi: 1,
  appId: "test.feed-seam",
  grants: "net.fetch https://feed.test",
  answer,
};

async function answer(source: string) {
  const mark = global.__feedMark;
  if (mark && source !== "feed") global.__feedMode = source;
  const reply = await fetch("https://feed.test/rows");
  if (mark) mark("parseStart");
  const entries: Entry[] = await reply.json();
  if (mark) mark("mapStart");
  const rows = entries.map((row) => ({
    id: row.source_id,
    title: row.headline,
    summary: row.description,
    category: row.category,
    author: row.author,
    rank: row.rank,
    available: row.available,
    annotation: row.annotation ?? null,
  }));
  if (mark) mark("mapEnd");
  return rows;
}
