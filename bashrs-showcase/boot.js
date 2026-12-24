// Loads the page's Rust module. Everything else is in bashrs-showcase/src.
import init, { start } from './bashrs_showcase.js';

try {
  await init({ module_or_path: './bashrs_showcase_bg.wasm' });
  start();
  document.getElementById('loading').remove();
} catch (error) {
  document.getElementById('loading').textContent =
    'This page could not start, so it shows only the first example. ' + error;
}
