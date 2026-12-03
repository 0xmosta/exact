// With no node_modules Bun resolves a package by auto-install: it takes the version in its cache, not the one
// package.json pins, and a script that then loads rolldown can spin at full CPU and print nothing (Bun 1.4.2).
// Imports are evaluated in order, so a module imports this on the line above its first package import.
import { isLauncher, modulesMissing, modulesRefusal } from './paths.mjs';

if (modulesMissing() && !isLauncher()) {
  console.error(`error: ${modulesRefusal()}`);
  process.exit(1);
}
