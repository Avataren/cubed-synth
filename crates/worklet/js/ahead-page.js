// For the page: starts the workers that play songs ahead of the sound, and connects them with the processor.
//
//   await context.audioWorklet.addModule('cubed-worklet.js');
//   await context.audioWorklet.addModule('ahead-worklet.js');
//   const node = new AudioWorkletNode(context, 'cubed-mixer', {numberOfInputs: 0, outputChannelCount: [2]});
//   const ahead = connectAhead(node, wasm);          // before the 'init' message transfers `wasm` away
//   node.port.postMessage({type: 'init', wasm, ...}, [wasm]);
//   node.port.postMessage({type: 'song', source, format, bytes, stopped: true, ahead: 0.683}, [bytes]);
//
// The four files (cubed-worklet.js, ahead-worklet.js, ahead-worker.js and this one) lie in one folder. No shared
// memory, and so no headers, are needed.

/** Two workers, so that a song plays on in one while the next is built in the other. Returns `close()`, which ends
 *  them: the songs they play fade out, and their voices end. `failed(error)` is called if one cannot run, and both are
 *  ended; a song that waited for them, and those that are asked for after it, are played in the audio thread. */
export function connectAhead(node, wasm, { count = 2, failed = () => {} } = {}) {
  let workers = [];
  const close = () => {
    if (workers.length === 0) return;
    for (const worker of workers) worker.terminate();
    workers = [];
    node.port.postMessage({ type: 'worker', port: null });
  };
  // Compiled once for all of them.
  const compiled = WebAssembly.compile(wasm);
  workers = Array.from({ length: count }, () => {
    const worker = new Worker(new URL('./ahead-worker.js', import.meta.url), { type: 'module' });
    const { port1, port2 } = new MessageChannel();
    const give = (error) => {
      close();
      failed(error);
    };
    worker.onerror = (event) => give(event.message || 'the worker did not start');
    compiled.then((module) => worker.postMessage({ type: 'init', wasm: module, port: port1 }, [port1]), give);
    node.port.postMessage({ type: 'worker', port: port2 }, [port2]);
    return worker;
  });
  return { close };
}
