// Tests for commands.js with a fake GitHub client. Run: node --test .github/scripts/
'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const { run, parseCommands, parseUsers } = require('./commands.js');

/** A fake Octokit that records calls. `permissions` maps login -> level. */
function fakeGithub({ permissions = {}, labels = ['bug', 'lgtm', 'approved', 'do-not-merge/hold'], runs = [] } = {}) {
  const calls = [];
  const record = (name) => async (args) => {
    calls.push({ name, args });
    return { data: {} };
  };
  const notFound = () => Object.assign(new Error('Not Found'), { status: 404 });
  const github = {
    rest: {
      repos: {
        async getCollaboratorPermissionLevel({ username }) {
          if (!(username in permissions)) throw notFound();
          return { data: { permission: permissions[username] } };
        },
      },
      issues: {
        addLabels: record('addLabels'),
        removeLabel: record('removeLabel'),
        addAssignees: record('addAssignees'),
        removeAssignees: record('removeAssignees'),
        update: record('update'),
        createComment: record('createComment'),
        async getLabel({ name }) {
          const found = labels.find((l) => l.toLowerCase() === name.toLowerCase());
          if (!found) throw notFound();
          return { data: { name: found } };
        },
      },
      reactions: { createForIssueComment: record('reaction') },
      pulls: { async get() { return { data: { head: { sha: 'abc123' } } }; } },
      actions: {
        async listWorkflowRunsForRepo() { return { data: { workflow_runs: runs } }; },
        reRunWorkflowFailedJobs: record('rerun'),
      },
    },
  };
  return { github, calls };
}

function event({ body, actor = 'reviewer', author = 'author', pr = true }) {
  return {
    repo: { owner: 'PsyDianOS', repo: 'PsyDian_OS' },
    payload: {
      comment: { id: 7, body, user: { login: actor } },
      issue: { number: 42, user: { login: author }, ...(pr ? { pull_request: {} } : {}) },
    },
  };
}

const core = { info() {} };
const named = (calls, name) => calls.filter((c) => c.name === name);

test('parses command lines and ignores code blocks and quotes', () => {
  const body = ['Looks good!', '/lgtm', '```', '/close', '```', '> /approve', '  /label  bug  ', 'see /retest later'].join('\n');
  assert.deepEqual(parseCommands(body), [
    { name: 'lgtm', args: '' },
    { name: 'label', args: 'bug' },
  ]);
});

test('parses usernames with or without @', () => {
  assert.deepEqual(parseUsers('@alice bob, @carol-x'), ['alice', 'bob', 'carol-x']);
  assert.deepEqual(parseUsers('@@@ ;rm'), []);
});

test('a member can /lgtm someone else\'s pull request', async () => {
  const { github, calls } = fakeGithub({ permissions: { reviewer: 'write' } });
  await run({ github, context: event({ body: '/lgtm' }), core });
  assert.deepEqual(named(calls, 'addLabels')[0].args.labels, ['lgtm']);
  assert.equal(named(calls, 'reaction')[0].args.content, '+1');
});

test('the author cannot /lgtm their own pull request', async () => {
  const { github, calls } = fakeGithub({ permissions: { author: 'admin' } });
  await run({ github, context: event({ body: '/lgtm', actor: 'author' }), core });
  assert.equal(named(calls, 'addLabels').length, 0);
  assert.match(named(calls, 'createComment')[0].args.body, /your own pull request/);
});

test('outsiders cannot use member commands', async () => {
  const { github, calls } = fakeGithub();
  await run({ github, context: event({ body: '/lgtm\n/hold', actor: 'stranger' }), core });
  assert.equal(named(calls, 'addLabels').length, 0);
  assert.equal(named(calls, 'reaction')[0].args.content, 'confused');
});

test('/approve needs an owner', async () => {
  const writer = fakeGithub({ permissions: { reviewer: 'write' } });
  await run({ github: writer.github, context: event({ body: '/approve' }), core });
  assert.equal(named(writer.calls, 'addLabels').length, 0);

  const owner = fakeGithub({ permissions: { reviewer: 'admin' } });
  await run({ github: owner.github, context: event({ body: '/approve' }), core });
  assert.deepEqual(named(owner.calls, 'addLabels')[0].args.labels, ['approved']);
});

test('/hold and /unhold add and remove the hold label', async () => {
  const { github, calls } = fakeGithub({ permissions: { reviewer: 'write' } });
  await run({ github, context: event({ body: '/hold' }), core });
  await run({ github, context: event({ body: '/unhold' }), core });
  assert.deepEqual(named(calls, 'addLabels')[0].args.labels, ['do-not-merge/hold']);
  assert.equal(named(calls, 'removeLabel')[0].args.name, 'do-not-merge/hold');
});

test('/label adds existing labels only, never reserved ones', async () => {
  const { github, calls } = fakeGithub({ permissions: { reviewer: 'write' } });
  await run({ github, context: event({ body: '/label BUG\n/label lgtm\n/label nope' }), core });
  assert.deepEqual(named(calls, 'addLabels').map((c) => c.args.labels), [['bug']]);
  const reply = named(calls, 'createComment')[0].args.body;
  assert.match(reply, /set by its own command/);
  assert.match(reply, /no label called "nope"/);
});

test('/assign without a name assigns the commenter', async () => {
  const { github, calls } = fakeGithub({ permissions: { reviewer: 'write' } });
  await run({ github, context: event({ body: '/assign', pr: false }), core });
  await run({ github, context: event({ body: '/assign @alice bob' }), core });
  assert.deepEqual(named(calls, 'addAssignees').map((c) => c.args.assignees), [['reviewer'], ['alice', 'bob']]);
});

test('the author may /close their own issue, others may not', async () => {
  const own = fakeGithub();
  await run({ github: own.github, context: event({ body: '/close', actor: 'author', pr: false }), core });
  assert.equal(named(own.calls, 'update')[0].args.state, 'closed');

  const other = fakeGithub();
  await run({ github: other.github, context: event({ body: '/close', actor: 'stranger', pr: false }), core });
  assert.equal(named(other.calls, 'update').length, 0);
});

test('/retest re-runs only failed runs of the latest commit', async () => {
  const runs = [
    { id: 1, status: 'completed', conclusion: 'failure' },
    { id: 2, status: 'completed', conclusion: 'success' },
    { id: 3, status: 'completed', conclusion: 'cancelled' },
  ];
  const { github, calls } = fakeGithub({ permissions: { reviewer: 'write' }, runs });
  await run({ github, context: event({ body: '/retest' }), core });
  assert.deepEqual(named(calls, 'rerun').map((c) => c.args.run_id), [1, 3]);
});

test('/retest with nothing failed is refused politely', async () => {
  const { github, calls } = fakeGithub({ permissions: { reviewer: 'write' } });
  await run({ github, context: event({ body: '/retest' }), core });
  assert.match(named(calls, 'createComment')[0].args.body, /no failed CI run/);
});

test('PR-only commands are refused on issues', async () => {
  const { github, calls } = fakeGithub({ permissions: { reviewer: 'write' } });
  await run({ github, context: event({ body: '/lgtm', pr: false }), core });
  assert.match(named(calls, 'createComment')[0].args.body, /only works on pull requests/);
});

test('comments without known commands do nothing', async () => {
  const { github, calls } = fakeGithub({ permissions: { reviewer: 'write' } });
  await run({ github, context: event({ body: 'See /usr/bin and /foo\nthanks' }), core });
  assert.equal(calls.length, 0);
});

test('names inherited from Object.prototype are not commands', async () => {
  const { github, calls } = fakeGithub();
  // `constructor` is a property of every JavaScript object.
  await run({ github, context: event({ body: '/constructor', actor: 'stranger' }), core });
  assert.equal(calls.length, 0);
});

test('/help is open to everyone', async () => {
  const { github, calls } = fakeGithub();
  await run({ github, context: event({ body: '/help', actor: 'stranger' }), core });
  assert.match(named(calls, 'createComment')[0].args.body, /\/lgtm/);
});
