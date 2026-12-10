'use strict';

const net = require('net');
const crypto = require('crypto');
const EventEmitter = require('events');

const OP_HANDSHAKE = 0;
const OP_FRAME = 1;
const OP_CLOSE = 2;
const OP_PING = 3;
const OP_PONG = 4;

function encodeFrame(op, payload) {
  const json = Buffer.from(JSON.stringify(payload), 'utf8');
  const header = Buffer.alloc(8);
  header.writeInt32LE(op, 0);
  header.writeInt32LE(json.length, 4);
  return Buffer.concat([header, json]);
}

class DiscordIPC extends EventEmitter {
  constructor(clientId) {
    super();
    this.clientId = String(clientId || '').trim();
    this.socket = null;
    this.connected = false;
    this.ready = false;
    this.buffer = Buffer.alloc(0);
    this.pending = new Map();
    this.user = null;
  }

  async connect() {
    if (!this.clientId || !/^\d{17,20}$/.test(this.clientId)) {
      throw new Error('Invalid Discord Client ID (must be a 17-20 digit Application ID).');
    }

    let lastError = null;
    for (let i = 0; i < 10; i++) {
      const pipePath = `\\\\.\\pipe\\discord-ipc-${i}`;
      try {
        await this._connectToPipe(pipePath);
        return this.user;
      } catch (err) {
        lastError = err;
        // If Discord explicitly rejected our client ID, stop trying other pipes
        if (err && err.fatal) {
          throw err;
        }
      }
    }

    throw lastError || new Error('Could not connect to Discord desktop client (is Discord running?).');
  }

  _connectToPipe(pipePath) {
    return new Promise((resolve, reject) => {
      let settled = false;
      const socket = net.createConnection(pipePath);
      this.buffer = Buffer.alloc(0);

      const finishReject = (err) => {
        if (!settled) {
          settled = true;
          socket.destroy();
          reject(err);
        }
      };

      const handshakeTimeout = setTimeout(() => {
        finishReject(new Error(`Handshake timeout on ${pipePath}`));
      }, 5000);

      socket.once('error', (err) => {
        clearTimeout(handshakeTimeout);
        finishReject(err);
      });

      socket.once('connect', () => {
        this.socket = socket;
        this.connected = true;
        socket.write(encodeFrame(OP_HANDSHAKE, { v: 1, client_id: this.clientId }));
      });

      socket.on('data', (chunk) => {
        this.buffer = Buffer.concat([this.buffer, chunk]);
        while (this.buffer.length >= 8) {
          const op = this.buffer.readInt32LE(0);
          const len = this.buffer.readInt32LE(4);
          if (len < 0 || len > 10 * 1024 * 1024) {
            clearTimeout(handshakeTimeout);
            finishReject(new Error('Invalid IPC frame length'));
            return;
          }
          if (this.buffer.length < 8 + len) {
            break;
          }
          const raw = this.buffer.subarray(8, 8 + len).toString('utf8');
          this.buffer = this.buffer.subarray(8 + len);

          let msg;
          try {
            msg = JSON.parse(raw);
          } catch {
            continue;
          }

          if (op === OP_PING) {
            this._writeFrame(OP_PONG, msg);
            continue;
          }

          if (op === OP_CLOSE) {
            clearTimeout(handshakeTimeout);
            const reason = (msg && msg.message) ? `${msg.message} (code ${msg.code})` : 'Connection closed by Discord';
            const err = new Error(reason);
            if (msg && (msg.code === 4000 || msg.code === 4002 || msg.code === 4003)) {
              err.fatal = true;
            }
            if (!settled) {
              finishReject(err);
            } else {
              this.emit('error', err);
            }
            return;
          }

          if (op === OP_FRAME) {
            if (msg.cmd === 'DISPATCH' && msg.evt === 'READY') {
              clearTimeout(handshakeTimeout);
              this.ready = true;
              this.user = msg.data && msg.data.user ? msg.data.user : null;
              if (!settled) {
                settled = true;
                resolve(this.user);
              }
              this.emit('ready', this.user);
              continue;
            }

            if (msg.nonce && this.pending.has(msg.nonce)) {
              const handler = this.pending.get(msg.nonce);
              this.pending.delete(msg.nonce);
              if (msg.evt === 'ERROR') {
                handler.reject(new Error((msg.data && msg.data.message) || 'Discord RPC error'));
              } else {
                handler.resolve(msg.data);
              }
            }
          }
        }
      });

      socket.on('close', () => {
        clearTimeout(handshakeTimeout);
        const wasReady = this.ready;
        this.connected = false;
        this.ready = false;
        this.socket = null;
        for (const [, handler] of this.pending) {
          handler.reject(new Error('Discord IPC disconnected'));
        }
        this.pending.clear();
        if (!settled) {
          settled = true;
          reject(new Error(`Pipe closed: ${pipePath}`));
        } else if (wasReady) {
          this.emit('disconnected');
        }
      });
    });
  }

  _writeFrame(op, payload) {
    if (!this.socket || !this.connected) {
      throw new Error('Not connected to Discord IPC');
    }
    this.socket.write(encodeFrame(op, payload));
  }

  request(cmd, args) {
    return new Promise((resolve, reject) => {
      if (!this.ready || !this.socket) {
        reject(new Error('Discord IPC is not ready'));
        return;
      }
      const nonce = crypto.randomUUID();
      const timeout = setTimeout(() => {
        if (this.pending.has(nonce)) {
          this.pending.delete(nonce);
          reject(new Error(`IPC request timed out: ${cmd}`));
        }
      }, 5000);

      this.pending.set(nonce, {
        resolve: (data) => {
          clearTimeout(timeout);
          resolve(data);
        },
        reject: (err) => {
          clearTimeout(timeout);
          reject(err);
        }
      });

      try {
        this._writeFrame(OP_FRAME, { cmd, args, nonce });
      } catch (err) {
        clearTimeout(timeout);
        this.pending.delete(nonce);
        reject(err);
      }
    });
  }

  async setActivity(activity) {
    return this.request('SET_ACTIVITY', {
      pid: process.pid,
      activity: activity || null
    });
  }

  async clearActivity() {
    if (!this.ready) return;
    try {
      await this.setActivity(null);
    } catch {
      // Ignore errors on shutdown
    }
  }

  destroy() {
    this.ready = false;
    this.connected = false;
    if (this.socket) {
      try {
        this.socket.end();
        this.socket.destroy();
      } catch {
        // Ignore
      }
      this.socket = null;
    }
  }
}

module.exports = { DiscordIPC };
