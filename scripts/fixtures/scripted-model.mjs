// A stand-in for a model on a free loopback port. It speaks as much of the
// Responses API as the installed Codex needs and answers from a script.
import {once} from 'node:events';
import {createServer} from 'node:http';

export const command = (cmd, options = {}) => ({name: 'exec_command', arguments: {cmd, ...options}});

const isOutput = item => /_output$/u.test(item.type ?? '');
const plain = output => typeof output === 'string' ? output : JSON.stringify(output);
const pieces = text => text.match(/[\s\S]{1,12}/gu) ?? [];

// The host asks for an answer of a certain shape. A script names only the
// fields that matter for its check.
function complete(schema, answer) {
  const empty = {array: [], boolean: false, integer: 0, number: 0, string: ''};
  return Object.fromEntries(Object.entries(schema.properties).map(([name, field]) => {
    if (name in answer) return [name, answer[name]];
    if (field.type === 'object') return [name, complete(field, {})];
    return [name, field.enum ? field.enum[0] : empty[field.type]];
  }));
}

// Codex tells the end of a sub-agent in a message of the user as well, and the
// host tells in one why it has refused a request. Neither starts a turn.
const starts = item => item.role === 'user' && !/<subagent_notification>|Quorum이 허용하지 않았습니다/u.test(JSON.stringify(item));

// A review passes every check that the host names in its request.
function passed(body) {
  const ids = /"requiredCheckIds":(\[[^\]]*\])/u.exec(body.replaceAll('\\"', '"'))[1];
  return {message: '검사 결과를 확인했습니다.', verdict: 'PASS',
    checks: JSON.parse(ids).map(id => ({id, status: 'passed', basis: 'inspection', evidence: 'README.md:1', verificationId: '', recheckCommand: '', recheckCwd: ''}))};
}

// A turn is {calls, answer, pace, review: {calls}, helper: {calls}, failures}. The
// model asks for one call after the other and then answers. The arguments of a
// call may be a function of the outputs so far. A failure takes the place of the
// next reply: {status, error}, with status 200 for one inside of the stream.
export async function scriptedModel(t) {
  let turn = {};
  const model = {
    // The last request of the turn, of its review and of its sub-agent: {body, outputs, tools}.
    first: undefined,
    review: undefined,
    helper: undefined,
    script(next) {
      turn = {...next, failures: [...next.failures ?? []]};
      model.first = model.review = model.helper = undefined;
    },
  };

  const server = createServer(async (request, response) => {
    let body = '';
    for await (const chunk of request) body += chunk;
    if (!request.url.endsWith('/responses')) return response.writeHead(404).end('{}');
    const {input = [], tools = [], text} = JSON.parse(body);
    const schema = text?.format?.schema;
    const part = request.headers['x-openai-subagent'] ? 'helper' : schema?.properties.verdict ? 'review' : 'first';
    const outputs = input.slice(input.findLastIndex(starts) + 1).filter(isOutput).map(item => plain(item.output));
    model[part] = {body, outputs, tools: tools.map(tool => tool.name ?? tool.type)};

    const failure = turn.failures.shift();
    if (failure && failure.status !== 200) {
      response.writeHead(failure.status, {'content-type': 'application/json'});
      return response.end(JSON.stringify({error: failure.error}));
    }
    response.writeHead(200, {'content-type': 'text/event-stream'});
    const send = event => response.write(`event: ${event.type}\ndata: ${JSON.stringify(event)}\n\n`);
    const id = 'reply-' + Date.now();
    send({type: 'response.created', response: {id}});
    if (failure) {
      send({type: 'response.failed', response: {id, status: 'failed', error: failure.error}});
      return response.end();
    }
    const {calls} = part === 'first' ? turn : turn[part] ?? {};
    const {arguments: values, ...call} = calls?.[outputs.length] ?? {};
    if (call.name) {
      const given = typeof values === 'function' ? values(outputs) : values;
      send({type: 'response.output_item.done', item: {type: 'function_call', call_id: `call-${id}`, ...call, arguments: JSON.stringify(given)}});
    } else {
      const answer = part === 'review' ? passed(body) : {message: '확인했습니다.', ...turn.answer};
      await speak(send, 'message-' + id, schema ? JSON.stringify(complete(schema, answer)) : answer.message, turn.pace);
    }
    const usage = {input_tokens: 10, input_tokens_details: null, output_tokens: 5, output_tokens_details: null, total_tokens: 15};
    send({type: 'response.completed', response: {id, usage}});
    response.end();
  });
  server.listen(0, '127.0.0.1');
  await once(server, 'listening');
  t.after(() => {
    server.closeAllConnections();
    server.close();
  });
  model.url = `http://127.0.0.1:${server.address().port}/v1`;
  return model;
}

async function speak(send, id, words, pace) {
  const item = {type: 'message', role: 'assistant', id};
  send({type: 'response.output_item.added', output_index: 0, item: {...item, content: []}});
  for (const delta of pieces(words)) {
    send({type: 'response.output_text.delta', item_id: id, output_index: 0, content_index: 0, delta});
    if (pace) await new Promise(done => setTimeout(done, pace));
  }
  send({type: 'response.output_item.done', item: {...item, content: [{type: 'output_text', text: words}]}});
}
