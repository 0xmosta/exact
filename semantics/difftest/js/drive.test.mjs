import { expect, test } from 'bun:test';
import { createDocument } from '../../../host/web-js/dom.js';
import { fire, listening } from './drive.mjs';

test("a click runs its target's capture listeners before its others", () => {
  const button = Object.create(listening), ran = [];
  button.addEventListener('click', () => ran.push('bubble'));
  button.addEventListener('click', () => ran.push('capture'), true);
  button.addEventListener('click', () => ran.push('capture option'), { capture: true });
  button.addEventListener('input', () => ran.push('another event'), true);
  fire(button, 'click');
  expect(ran).toEqual(['capture', 'capture option', 'bubble']);
});

test('importing the driver leaves the render DOM as dom.js made it', () => {
  // Every document of a process shares dom.js's prototypes, and another test file's elements are among them.
  const document = createDocument(), element = document.createElement('div');
  element.ownerDocument = document;
  expect(element.ownerDocument).toBe(document);
});
