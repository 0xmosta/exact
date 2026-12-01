// LLP 1126: generated configuration identities and the metadata WidgetKit reads.
import { test } from 'bun:test';
import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, rmSync, writeFileSync, readFileSync } from 'node:fs';
import { resolve } from 'node:path';
import { tmpdir } from 'node:os';
import { widgetBundleSource, widgetCompilation, widgetEntityKeys } from '../host/apple/widgets.mjs';
import { intentsMetadata } from '../host/apple/intents.mjs';

test('a configured widget generates an AppIntentConfiguration whose intent names its chosen values', () => {
  const configuration = { title: 'Piggybank "plan"', parameters: [{ name: 'categories', type: 'enum', title: 'Categories', default: 'automatic',
    values: [{ value: 'automatic', title: 'Automatic' }, { value: 'one', title: '1' }, { value: 'seven', title: '7' }] }] };
  const source = widgetBundleSource([{ kind: 'add', families: ['systemSmall'] }, { kind: 'plan-card', families: ['systemSmall'], configuration }, { kind: 'plan_card', families: ['systemSmall'], configuration }]);
  const kind = 'Configure_706c616e2d63617264', parameter = `${kind}_63617465676f72696573`;
  assert.ok(source.includes(`intent: ${kind}.self`));
  assert.ok(source.includes('intent: Configure_706c616e5f63617264.self'));
  assert.match(source, /StaticConfiguration\(kind: kind, provider: ExactTimelineProvider\(kind: kind\)\)/);
  assert.ok(source.includes('case v6f6e65 = "6f6e65"'));
  assert.ok(source.includes(`var \`parameter_categories\`: ${parameter}?`));
  assert.ok(source.includes('(`parameter_categories` ?? .v6175746f6d61746963).exactValue'));
  const reordered = widgetBundleSource([{ kind: 'plan_card', families: ['systemSmall'], configuration }, { kind: 'plan-card', families: ['systemSmall'], configuration }]);
  for (const name of [kind, 'Configure_706c616e5f63617264']) {
    assert.ok(reordered.includes(`intent: ${name}.self`));
  }
  const other = { name: 'detail', type: 'enum', title: 'Detail', values: [{ value: 'brief', title: 'Brief' }] };
  const declarations = parameters => widgetBundleSource([{ kind: 'plan-card', families: ['systemSmall'], configuration: { ...configuration, parameters } }]);
  const before = declarations([other, ...configuration.parameters]);
  const after = declarations([...configuration.parameters, other]);
  const enumNames = text => [...text.matchAll(/enum (\w+): String, AppEnum/g)].map(m => m[1]).sort();
  assert.deepEqual(enumNames(before), enumNames(after));
  assert.deepEqual(enumNames(after), [parameter, `${kind}_64657461696c`].sort());
  assert.match(source, /static var title: LocalizedStringResource = "Piggybank \\"plan\\""/, 'labels are escaped Swift literals');
  assert.match(source, /IntentDescription\("Piggybank \\"plan\\""\)/, 'the description defaults to the title');
});

test('an entity parameter generates one entity type for its kind and an optional parameter', () => {
  const book = { name: 'book', type: 'entity', title: 'Favourite', entity: 'book' };
  const rows = { name: 'rows', type: 'enum', title: 'Rows', values: [{ value: 'one', title: '1' }] };
  const entries = [{ kind: 'library', families: ['systemSmall'], configuration: { title: 'Shelf', parameters: [book] } },
    { kind: 'reading', families: ['accessoryRectangular'], configuration: { title: 'Reading', parameters: [rows, book] } }];
  const entities = { book: { title: 'Book "kind"' } };
  const source = widgetBundleSource(entries, { entities });
  assert.equal(source.match(/struct Entity_626f6f6b: AppEntity/g).length, 1, 'two parameters of one kind share its type');
  assert.ok(source.includes('static var typeDisplayRepresentation: TypeDisplayRepresentation = "Book \\"kind\\""'));
  assert.ok(source.includes('static let exactTitle = "Book \\"kind\\""'));
  assert.ok(source.includes('@Parameter(title: "Favourite") var `parameter_book`: Entity_626f6f6b?'), 'no default: nothing is chosen until the person chooses');
  assert.ok(source.includes('{ ["book": `parameter_book`?.id].compactMapValues { $0 } }'));
  assert.ok(source.includes('{ ["rows": (`parameter_rows` ?? .v6f6e65).exactValue].merging(["book": `parameter_book`?.id].compactMapValues { $0 }) { $1 } }'));
  // The watch offers fixed values only: an entry with none left is a static widget there.
  const watch = widgetBundleSource(entries, { platform: 'watchos', entities });
  assert.ok(!watch.includes('Entity_') && !watch.includes('parameter_book'));
  assert.ok(watch.includes('let kind = "library"\n    var body: some WidgetConfiguration {\n        StaticConfiguration('));
  assert.deepEqual([...watch.matchAll(/description: ("[^"]*")\) \}\(\)/g)].map(m => m[1]), ['"Rows: 1"']);
  assert.ok(watch.includes('{ ["rows": (`parameter_rows` ?? .v6f6e65).exactValue] }'));
});

test('a row within another reads the parent row of each intent that has both', () => {
  const shelf = { name: 'shelf', type: 'entity', title: 'Shelf', entity: 'shelf' }, book = { name: 'book', type: 'entity', title: 'Book', entity: 'book' };
  const entries = [{ kind: 'library', families: ['systemSmall'], configuration: { title: 'Library', parameters: [book] } },
    { kind: 'progress', families: ['systemSmall'], configuration: { title: 'Progress', parameters: [shelf, book] } },
    { kind: 'cover', families: ['systemSmall'], configuration: { title: 'Cover', parameters: [shelf, book] } },
    { kind: 'shelves', families: ['systemSmall'], configuration: { title: 'Shelves', parameters: [shelf] } }];
  const entities = { shelf: { title: 'Shelf' }, book: { title: 'Book', within: 'shelf' } };
  const source = widgetBundleSource(entries, { entities });
  const query = name => source.split(`struct ${name}_Query: EntityStringQuery {`)[1].split('\n}\n')[0];
  const bookQuery = query('Entity_626f6f6b');
  assert.deepEqual([...bookQuery.matchAll(/@IntentParameterDependency<(\w+)>/g)].map(m => m[1]), ['Configure_70726f6772657373', 'Configure_636f766572'],
    'one dependency per intent with both rows, none for library (no shelf row) or shelves (no book row)');
  const within = 'within: exactParent0.flatMap { exactEntityID($0.`parameter_shelf`) } ?? exactParent1.flatMap { exactEntityID($0.`parameter_shelf`) }';
  assert.ok(bookQuery.includes(`exactPublished(matching: string, ${within})`), 'text search follows the parent');
  assert.ok(bookQuery.includes(`exactPublished(${within})`), 'the list follows the parent');
  assert.ok(bookQuery.includes('exactChosen(identifiers) }'), 'a saved id is answered whatever the parent');
  assert.ok(!query('Entity_7368656c66').includes('IntentParameterDependency'), 'the parent kind follows nothing');
  assert.ok(source.includes('["shelf": `parameter_shelf`?.id, "book": Entity_626f6f6b.exactChild(`parameter_book`?.id, parent: `parameter_shelf`?.id)].compactMapValues { $0 }'));
  assert.ok(source.includes('{ ["book": `parameter_book`?.id].compactMapValues { $0 } }'), 'with no parent row the child is read as chosen');
  assert.ok(source.includes('var exactSaved: [String: String] { ["shelf": `parameter_shelf`?.id, "book": `parameter_book`?.id].compactMapValues { $0 } }'), 'the placement record keeps the choices as saved');
  assert.equal(source.match(/var exactSaved: \[String: String\] \{ exactConfiguration \}/g).length, 2, 'which are the configuration where no row follows another');
  assert.equal(widgetBundleSource(entries, { entities: { shelf: { title: 'Shelf' }, book: { title: 'Book' } } }).includes('IntentParameterDependency'), false);
});

for (const [platform, sdkName, triple, alarm] of [
  ['ios', 'iphonesimulator', 'arm64-apple-ios17.0-simulator', 'ExactAlarms'],
  ['macos', 'macosx', 'arm64-apple-macos14.0', null],
  ['watchos', 'watchsimulator', 'arm64-apple-watchos10.0-simulator', null],
]) {
  const sdk = process.platform === 'darwin' && spawnSync('xcrun', ['--sdk', sdkName, '--show-sdk-path'], { encoding: 'utf8' });
  test.skipIf(!sdk || sdk.status !== 0)(`${platform}: generated widget choices compile and produce intent metadata`, () => {
    const dir = mkdtempSync(resolve(tmpdir(), 'exact-widget-intent-'));
    try {
      writeFileSync(resolve(dir, 'Stand-ins.swift'), `import SwiftUI
import WidgetKit
struct ExactWidgetEntry: TimelineEntry { let date: Date; var configuration: Data? }
struct ExactWidgetView: View { let entry: ExactWidgetEntry; var body: some View { Text(entry.date, style: .time) } }
struct ExactTimelineProvider: TimelineProvider {
    let kind: String
    func placeholder(in context: Context) -> ExactWidgetEntry { ExactWidgetEntry(date: Date()) }
    func getSnapshot(in context: Context, completion: @escaping (ExactWidgetEntry) -> Void) { completion(placeholder(in: context)) }
    func getTimeline(in context: Context, completion: @escaping (Timeline<ExactWidgetEntry>) -> Void) { getTimeline(in: context, configuration: nil, completion: completion) }
    func getTimeline(in context: Context, configuration: Data?, completion: @escaping (Timeline<ExactWidgetEntry>) -> Void) { completion(Timeline(entries: [placeholder(in: context)], policy: .never)) }
}
extension EnvironmentValues { var widgetDisplayGamut: String { get { "srgb" } set {} } }
extension ExactConfigurationEntity {
    static func exactPublished(matching text: String? = nil, within parent: String? = nil) -> [Self] { [] }
    static func exactChosen(_ ids: [String]) -> [Self] { ids.map { Self(id: $0, title: exactTitle, subtitle: nil) } }
    static func exactChild(_ id: String?, parent: String?) -> String? { parent == "elsewhere" ? nil : id }
}
func exactEntityID<E: ExactConfigurationEntity>(_ entity: E?) -> String? { entity?.id }
enum ExactPlacementsFile { static func record(kind: String, parameters: [String], digest: String, asked: [String: String], query: (@escaping ([[String: String]?]?) -> Void) -> Void) {} }
`);
      const runApple = (cmd, args) => {
        // `swiftc` leaves a `TemporaryDirectory.*` in TMPDIR each run: the children's TMPDIR is this test's directory, removed after.
        const result = spawnSync(cmd, args, { encoding: 'utf8', env: { ...process.env, TMPDIR: dir } });
        assert.equal(result.status, 0, result.stderr || result.stdout);
        return result;
      };
      const configuration = { title: 'Piggybank "plan"', parameters: [
        { name: 'categories', type: 'enum', title: 'Categories', default: 'two', values: [{ value: 'one', title: '1' }, { value: 'two', title: '2' }] },
        { name: 'detail', type: 'enum', title: 'Detail', values: [{ value: '\u00e9', title: 'Composed' }, { value: 'e\u0301', title: 'Decomposed' }] },
        { name: 'shelf', type: 'entity', title: 'Shelf', entity: 'shelf' },
        { name: 'book', type: 'entity', title: 'Book', entity: 'book' },
      ] };
      const families = platform === 'watchos' ? ['accessoryRectangular'] : ['systemSmall'];
      const entries = [{ kind: 'add', families }, ...['plan-card', 'plan_card'].map(kind => ({ kind, families, configuration }))];
      const file = resolve(dir, 'WidgetBundle.swift'), values = resolve(dir, 'values.swiftconstvalues');
      writeFileSync(file, widgetBundleSource(entries, { platform, entities: { shelf: { title: 'Shelf' }, book: { title: 'Book', within: 'shelf' } }, alarmMember: alarm ? '; if #available(iOS 26.0, *) { ExactAlarmCountdown() }' : '' }));
      const compilation = widgetCompilation({ entries, platform, activities: false, alarm, source: file, values, directory: dir });
      assert.equal(compilation.args.filter(a => a === '-module-name').length, 1);
      assert.equal(compilation.moduleName, alarm ?? 'ExactWidgets');
      const sources = compilation.sources.filter(p => !/\/(Timeline|WidgetTimelineWaiters)\.swift$/.test(p));
      sources.push(resolve(dir, 'Stand-ins.swift'));
      const sdkPath = sdk.stdout.trim(), binary = resolve(dir, 'Widget.o');
      runApple('xcrun', ['--sdk', sdkName, 'swiftc', '-parse-as-library', '-O', '-target', triple, '-sdk', sdkPath,
        ...compilation.args, '-emit-object', ...sources, '-o', binary]);
      const metadata = intentsMetadata({ moduleName: compilation.moduleName, dir, sdk: sdkPath, triple, platform,
        deployment: platform === 'ios' ? '17.0' : platform === 'macos' ? '14.0' : '10.0', binary, sources, values, runApple });
      const actions = JSON.parse(readFileSync(resolve(metadata, 'extract.actionsdata'), 'utf8'));
      assert.ok(JSON.stringify(actions).includes('Configure_706c616e2d63617264'), `${platform}: configuration metadata missing`);
      for (const parameter of ['categories', 'detail']) assert.ok(JSON.stringify(actions).includes(parameter), `${platform}: parameter metadata missing`);
      // Edit Widget lists an entity parameter's choices through its type's query; the watch has no such parameter.
      const offered = platform !== 'watchos';
      assert.deepEqual(Object.keys(actions.entities).sort(), offered ? ['Entity_626f6f6b', 'Entity_7368656c66'] : []);
      assert.deepEqual(Object.keys(actions.queries).sort(), offered ? ['Entity_626f6f6b_Query', 'Entity_7368656c66_Query'] : []);
      assert.equal(actions.actions.Configure_706c616e2d63617264.parameters.some(p => p.name === 'parameter_book' && p.isOptional), offered);
      if (platform === 'macos') {
        writeFileSync(file, readFileSync(file, 'utf8').replace('@main struct ExactWidgets', 'struct ExactWidgets'));
        const checks = resolve(dir, 'RoundTrip.swift');
        const intent = 'Configure_706c616e2d63617264', enumeration = `${intent}_64657461696c`;
        writeFileSync(checks, `@main struct RoundTrip {
    static func main() {
        let intent = ${intent}()
        ${configuration.parameters[1].values.map(({ value }) => {
          const bytes = Buffer.from(value, 'utf8');
          return `intent.parameter_detail = ${enumeration}(rawValue: ${enumeration}.v${bytes.toString('hex')}.rawValue)!
        precondition(Array(intent.exactConfiguration["detail"]!.utf8) == [${[...bytes].join(', ')}])`;
        }).join('\n        ')}
        precondition(intent.exactConfiguration["book"] == nil)
        intent.parameter_book = Entity_626f6f6b(id: "b1", title: "Piranesi", subtitle: nil)
        precondition(intent.exactConfiguration["book"] == "b1")
        intent.parameter_shelf = Entity_7368656c66(id: "elsewhere", title: "Elsewhere", subtitle: nil)
        precondition(intent.exactConfiguration["book"] == nil && intent.exactConfiguration["shelf"] == "elsewhere")
        precondition(intent.exactSaved["book"] == "b1" && intent.exactSaved["shelf"] == "elsewhere" && intent.exactSaved["categories"] == "two")
    }
}`);
        const executable = resolve(dir, 'RoundTrip');
        runApple('xcrun', ['--sdk', sdkName, 'swiftc', '-parse-as-library', '-target', triple, '-sdk', sdkPath,
          ...sources, checks, '-o', executable]);
        runApple(executable, []);
      }
    } finally { rmSync(dir, { recursive: true, force: true }); }
  }, 120_000);
}

test('the mark of a placement record follows what a row can hold, not how it reads', () => {
  const period = { name: 'period', type: 'enum', title: 'Period', default: 'week', values: [{ value: 'day', title: 'Day' }, { value: 'week', title: 'Week' }] };
  const shelf = { name: 'shelf', type: 'entity', title: 'Shelf', entity: 'shelf' }, book = { name: 'book', type: 'entity', title: 'Book', entity: 'book' };
  const app = (parameters, entities = { shelf: { title: 'Shelf' }, book: { title: 'Book', within: 'shelf' } }) => ({ manifest: { intents: { entities },
    widgets: [{ kind: 'progress', families: ['systemSmall'], configuration: { title: 'Progress', parameters } }, { kind: 'plain', families: ['systemSmall'] }] } });
  const mark = (...given) => widgetEntityKeys(app(...given)).ExactWidgetParameters.progress;
  const first = mark([period, shelf, book]);
  assert.deepEqual({ names: first.names, within: first.within }, { names: ['period', 'shelf', 'book'], within: { book: { kind: 'book', row: 'shelf' } } });
  assert.deepEqual(Object.keys(widgetEntityKeys(app([period, shelf, book])).ExactWidgetParameters), ['progress'], 'a widget with no row has no record to mark');
  assert.equal(mark([{ ...period, title: 'Span', values: period.values.map(v => ({ ...v, title: v.value })) }, { ...shelf, title: 'Where' }, book]).digest, first.digest, 'titles change no saved value');
  for (const [why, other] of [
    ['a value the build no longer offers', [{ ...period, default: 'day', values: [period.values[0]] }, shelf, book]],
    ['another default', [{ ...period, default: 'day' }, shelf, book]],
    ['a row of another kind', [period, shelf, { ...book, entity: 'shelf' }]],
    ['another order', [shelf, period, book]],
  ]) assert.notEqual(mark(other).digest, first.digest, why);
  const loose = mark([period, shelf, book], { shelf: { title: 'Shelf' }, book: { title: 'Book' } });
  assert.notEqual(loose.digest, first.digest, 'a row that stops following another');
  assert.equal(loose.within, undefined);
  const source = widgetBundleSource(app([period, shelf, book]).manifest.widgets, { entities: app([]).manifest.intents.entities });
  assert.ok(source.includes(`static let exactDigest = "${first.digest}"`), 'the extension writes the mark the app compares');
  const mac = widgetBundleSource(app([period, shelf, book]).manifest.widgets, { platform: 'macos', entities: app([]).manifest.intents.entities });
  assert.ok(mac.includes(`static let exactDigest = "${widgetEntityKeys(app([period, shelf, book]), 'macos').ExactWidgetParameters.progress.digest}"`), 'on the Mac too');
});

test('parameter names cannot shadow generated intent members', () => {
  const parameters = ['title', 'description', 'exactConfiguration', 'exactSaved', 'exactParameters', 'exactDigest', 'exactRecommendations', 'self'].map(name => ({
    name, type: 'enum', title: name, values: [{ value: 'one', title: '1' }],
  }));
  const source = widgetBundleSource([{ kind: 'card', families: ['systemSmall'], configuration: { title: 'Card', parameters } }]);
  for (const { name } of parameters) {
    assert.ok(source.includes(`var \`parameter_${name}\`:`));
    assert.ok(source.includes(`"${name}": (\`parameter_${name}\` ?? .v6f6e65).exactValue`));
  }
});

test('watch recommendations cover the product of choices with the default first', () => {
  const parameters = [
    { name: 'rows', type: 'enum', title: 'Rows', default: 'two', values: [{ value: 'one', title: '1' }, { value: 'two', title: '2' }] },
    { name: 'detail', type: 'enum', title: 'Detail', values: [{ value: 'brief', title: 'Brief' }, { value: 'full', title: 'Full' }] },
  ];
  const source = widgetBundleSource([{ kind: 'card', families: ['accessoryRectangular'], configuration: { title: 'Card', parameters } }], { platform: 'watchos' });
  const choices = [...source.matchAll(/intent\.`parameter_rows` = \.(\w+); intent\.`parameter_detail` = \.(\w+)/g)].map(m => m.slice(1));
  assert.deepEqual(choices, [['v74776f', 'v6272696566'], ['v74776f', 'v66756c6c'], ['v6f6e65', 'v6272696566'], ['v6f6e65', 'v66756c6c']]);
  for (const label of ['Rows: 2, Detail: Brief', 'Rows: 2, Detail: Full', 'Rows: 1, Detail: Brief', 'Rows: 1, Detail: Full']) assert.ok(source.includes(JSON.stringify(label)));
  parameters[0].values.forEach(v => { v.title = 'Same'; });
  const duplicateLabels = widgetBundleSource([{ kind: 'card', families: ['accessoryRectangular'], configuration: { title: 'Card', parameters } }], { platform: 'watchos' });
  assert.ok(duplicateLabels.includes('Rows: Same (one), Detail: Brief'));
  assert.ok(duplicateLabels.includes('Rows: Same (two), Detail: Brief'));
  parameters[0].values.push({ value: 'three', title: 'Same (one)' });
  const descriptions = () => {
    const source = widgetBundleSource([{ kind: 'card', families: ['accessoryRectangular'], configuration: { title: 'Card', parameters } }], { platform: 'watchos' });
    return [...source.matchAll(/description: ("(?:[^"\\]|\\.)*")\) \}\(\)/g)].map(m => JSON.parse(m[1]).normalize('NFC'));
  };
  const labels = descriptions();
  assert.equal(labels.length, 6);
  assert.equal(new Set(labels).size, labels.length, 'complete recommendation descriptions distinguish every choice');
  parameters[0].values.reverse();
  assert.deepEqual(descriptions().sort(), [...labels].sort(), 'disambiguation is stable across option reordering');
  parameters[0].values = [{ value: 'one', title: '\u00e9' }, { value: 'two', title: 'e\u0301' }];
  assert.equal(new Set(descriptions()).size, 4, 'Swift-equivalent titles still distinguish choices');
});
