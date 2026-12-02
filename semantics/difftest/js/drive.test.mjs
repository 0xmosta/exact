import { expect, test } from 'bun:test';
import { createDocument } from '../../../host/web-js/dom.js';
import { fire } from './drive.mjs';

test("a click runs its target's capture listeners before its others", () => {
  const button = createDocument().createElement('button'), ran = [];
  button.addEventListener('click', () => ran.push('bubble'));
  button.addEventListener('click', () => ran.push('capture'), true);
  button.addEventListener('click', () => ran.push('capture option'), { capture: true });
  button.addEventListener('input', () => ran.push('another event'), true);
  fire(button, 'click');
  expect(ran).toEqual(['capture', 'capture option', 'bubble']);
});
