export type ListedPage = { path: string; title: string; source: string; section: string };
export type OverviewPage = ListedPage & { description: string };

// The pages under a `##` heading for each section, in their order. As in the sidebar, a guide split into pages
// lists them one level below itself: they share its source and follow it.
export function bySection<P extends ListedPage>(pages: P[], url: (p: P) => string, fields: (p: P) => string): string {
  const split = (p: P) => {
    const first = pages.find(q => q.source === p.source);
    return first !== undefined && first !== p && first.path !== '/';
  };
  return [...new Set(pages.map(p => p.section))]
    .map(section => [`## ${section}`, '', ...pages.filter(p => p.section === section).map(p => `${split(p) ? '    ' : ''}- [${p.title}](${url(p)})${fields(p)}`)].join('\n'))
    .join('\n\n');
}

/** Render the `llms.txt` overview for a build's listed pages (shared between `postbuild.ts` and `app.ts` #1388). */
export function siteOverview(pages: OverviewPage[], origin: string, info: { name: string; description: string }): string {
  const mdUrl = (p: OverviewPage) => `${origin}${p.path === '/' ? '/index' : p.path}.md`;
  const whenToUse = `Use Exact when a person wants one app, written once, for the web, iOS, macOS, Android, Linux, Windows, tvOS, watchOS, Android TV or the terminal, or a website. [Agent resources](${origin}/docs/agents.md) says how to start.`;
  const source = 'The source is the [expo/exact](https://github.com/expo/exact) repository. Its [AGENTS.md](https://github.com/expo/exact/blob/main/AGENTS.md) has the instructions for coding agents.';
  return `# ${info.name}\n\n> ${info.description}\n\n${whenToUse}\n\n${source}\n\n[sitemap.md](${origin}/sitemap.md) lists the same pages with each one's type, last change and prerequisites.\n\n${bySection(pages, mdUrl, p => `: ${p.description}`)}\n`;
}
