// Only loaded by the isolated tool tests, never by npm start.
import { installToolRuntime } from '../lib/tool-runtime.js';
import { rustBinary } from './rust-binary.mjs';
installToolRuntime(rustBinary('quorum-runtime'));
