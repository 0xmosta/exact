// LLP 1094.000 D19: the page's port of the canonical form agrees with the runner's (plan/src/drag_html_tests.rs).
import { expect, test } from 'bun:test';
import { canonicalHtml } from './drag-html.js';

const canonical = (markup) => canonicalHtml(markup, ['assets/fuji.jpg', 'assets/rainier.jpg'], ['assets/card.jpg'], false);

test('the canonical form keeps the subset and collapses whitespace, as the runner writes it', () => {
  expect(canonical('  <p> <strong>Fuji</strong>\n\n and <em>Rainier</em> </p>\n <p>Two<br>  lines </p>'))
    .toEqual({ html: '<p><b>Fuji</b> and <i>Rainier</i></p><p>Two<br>lines</p>', refused: [] });
  expect(canonical('Fuji &amp; <b>富士</b> &lt;3<p>next</p>').html).toBe('<p>Fuji &amp; <b>富士</b> &lt;3</p><p>next</p>');
  expect(canonical('<p> </p><p>a\u0001b\u007fc &#x41;&#66;&nbsp;</p>').html).toBe('<p>abc AB </p>');
  expect(canonical('<P>Case <B>insensitive</B></P>').html).toBe('<p>Case <b>insensitive</b></p>');
});

test('the page admits pictures and links as the runner does', () => {
  expect(canonical('<p>Fuji</p><img src="assets/fuji.jpg" alt="Mount &quot;Fuji&quot;"><a href="https://example.com/fuji">a link</a>').html)
    .toBe('<p>Fuji</p><p><img src="assets/fuji.jpg" alt="Mount &quot;Fuji&quot;"><a href="https://example.com/fuji">a link</a></p>');
  const left = canonical('<img src="assets/card.jpg"><img src="assets/other.jpg"><a href="javascript:alert(1)">kept</a>');
  expect([left.html, left.refused.length]).toEqual(['<p>kept</p>', 3]);
  expect(canonicalHtml('<p>Card</p><img src="assets/card.jpg">', [], ['assets/card.jpg'], true).html).toBe('<p>Card</p><p><img src="assets/card.jpg"></p>');
  for (const markup of ['<img src="assets/rainier.jpg"><img src="assets/fuji.jpg">', '<img src="assets/fuji.jpg"><img src="assets/fuji.jpg">']) {
    const whole = canonical(markup);
    expect([whole.html, whole.refused[0].endsWith('the drag carries no formatted text')]).toEqual(['', true]);
  }
});

test('markup outside the subset or the nesting rule refuses the whole, in the runner\'s words', () => {
  for (const [markup, why] of [
    ['<div>x</div>', 'has a `div`'], ['<p><p>x</p></p>', 'a `p` stands only at the top'], ['<b><p>x</p></b>', 'a `p` stands only at the top'],
    ['<a href="https://example.com"><a href="https://example.com">x</a></a>', 'an `a` inside an `a`'], ['<b>x', 'opens a `b` it does not close'],
    ['<b><i>x</b></i>', 'closes a `b` while a `i` is open'], ['<img width="2" src="assets/fuji.jpg">', 'gives a `img` a `width`'],
    ['&copy;', 'writes `&copy;`'], ['<!-- note -->', 'has a comment'], ['Fuji <', 'ends a piece of markup with `<`'],
  ]) {
    const whole = canonical(markup);
    expect([markup, whole.html, whole.refused[0].includes(why)]).toEqual([markup, '', true]);
  }
  expect(canonical('Fuji & Rainier < Hood').html).toBe('<p>Fuji &amp; Rainier &lt; Hood</p>');
});
