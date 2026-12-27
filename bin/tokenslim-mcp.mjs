#!/usr/bin/env node
import { fileURLToPath } from 'node:url';
import { resolve } from 'node:path';
import { handleMcpMessage } from '../js/index.mjs';

/**
 * Starts the TokenSlim MCP JSON-RPC 2.0 server over `stdio`.
 * Supports both newline-delimited JSON-RPC (standard MCP stdio) and `Content-Length` framing.
 */
export function startMcpStdioServer() {
  let buffer = Buffer.alloc(0);

  process.stdin.on('data', (chunk) => {
    buffer = Buffer.concat([buffer, Buffer.isBuffer(chunk) ? chunk : Buffer.from(chunk)]);

    while (buffer.length > 0) {
      // Skip leading CR/LF whitespace between messages
      let start = 0;
      while (start < buffer.length && (buffer[start] === 0x0d || buffer[start] === 0x0a)) {
        start += 1;
      }
      if (start > 0) {
        buffer = buffer.subarray(start);
      }
      if (buffer.length === 0) break;

      const prefix = buffer.subarray(0, Math.min(32, buffer.length)).toString('ascii');
      if (/^content-length:/i.test(prefix)) {
        let sepIdx = buffer.indexOf('\r\n\r\n');
        let sepLen = 4;
        if (sepIdx === -1) {
          sepIdx = buffer.indexOf('\n\n');
          sepLen = 2;
        }
        if (sepIdx === -1) {
          // Wait for complete header block
          break;
        }
        const headerText = buffer.subarray(0, sepIdx).toString('ascii');
        const match = headerText.match(/content-length:\s*(\d+)/i);
        const bodyLen = match ? Number(match[1]) : 0;
        const totalNeeded = sepIdx + sepLen + bodyLen;
        if (buffer.length < totalNeeded) {
          // Wait for complete body bytes
          break;
        }
        const jsonPayload = buffer.subarray(sepIdx + sepLen, totalNeeded).toString('utf8');
        buffer = buffer.subarray(totalNeeded);

        const resp = handleMcpMessage(jsonPayload);
        if (resp !== null) {
          const respBytes = Buffer.byteLength(resp, 'utf8');
          process.stdout.write(`Content-Length: ${respBytes}\r\n\r\n${resp}`);
        }
      } else {
        const nlIdx = buffer.indexOf(0x0a);
        if (nlIdx === -1) {
          // Wait for newline
          break;
        }
        const line = buffer.subarray(0, nlIdx).toString('utf8').trim();
        buffer = buffer.subarray(nlIdx + 1);
        if (!line) continue;

        const resp = handleMcpMessage(line);
        if (resp !== null) {
          process.stdout.write(`${resp}\n`);
        }
      }
    }
  });

  process.stdin.resume();
}

const isDirectRun =
  process.argv[1] &&
  resolve(fileURLToPath(import.meta.url)) === resolve(process.argv[1]);

if (isDirectRun) {
  startMcpStdioServer();
}
