// The same scenario suites exercise both engines. This switch exists only in
// test fixtures and is never consulted by a Quorum server.
import { installToolRuntime } from '../lib/tool-runtime.js';
import { rustBinary, rustLibrary } from './rust-binary.mjs';
import { createRustWorkflow } from '../lib/rust-workflow.js';
import { createRustStorage } from '../lib/rust-storage.js';
import { openStore as openNodeStore } from '../lib/store.js';

export const workflow = process.env.QUORUM_TEST_RUST_WORKFLOW === '1'
  ? createRustWorkflow(rustLibrary('quorum-workflow')) : undefined;
export const openStore = workflow ? createRustStorage(rustLibrary('quorum-storage')).openStore : openNodeStore;
if (workflow) installToolRuntime(rustBinary('quorum-runtime'));
