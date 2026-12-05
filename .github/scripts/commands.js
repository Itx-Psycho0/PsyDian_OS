// Slash commands in issue and pull request comments, in the style of
// Kubernetes' Prow bot: /lgtm, /approve, /hold, /retest, /assign, /label, ...
//
// Called by .github/workflows/commands.yml through actions/github-script.
// It never checks out or runs pull request code: it only changes labels,
// assignees and open/closed state, and re-runs failed CI jobs.

'use strict';

const LGTM = 'lgtm';
const APPROVED = 'approved';
const HOLD = 'do-not-merge/hold';
// Labels that only their own command may set or remove.
const RESERVED = [LGTM, APPROVED, HOLD];

const MEMBER = ['admin', 'maintain', 'write'];
const OWNER = ['admin'];

const HELP = [
  '| Command | What it does | Who |',
  '|---|---|---|',
  '| `/lgtm` | Adds the `lgtm` label | members, not the author |',
  '| `/lgtm cancel` | Removes `lgtm` | members |',
  '| `/approve` | Adds the `approved` label | owners, not the author |',
  '| `/approve cancel` | Removes `approved` | owners |',
  '| `/hold`, `/unhold` | Adds or removes `do-not-merge/hold`, which blocks merging | members |',
  '| `/retest` | Re-runs failed CI jobs of this pull request | members |',
  '| `/assign [@user ...]` | Assigns people (yourself if no name) | members |',
  '| `/unassign [@user ...]` | Removes assignees (yourself if no name) | members |',
  '| `/label name`, `/remove-label name` | Adds or removes an existing label | members |',
  '| `/close`, `/reopen` | Closes or reopens | members, or the author |',
  '| `/help` | Shows this list | anyone |',
].join('\n');

/** Every `/command args` line of a comment, outside code blocks and quotes. */
function parseCommands(body) {
  const commands = [];
  let inFence = false;
  for (const raw of (body || '').split(/\r?\n/)) {
    const line = raw.trim();
    if (line.startsWith('```') || line.startsWith('~~~')) {
      inFence = !inFence;
      continue;
    }
    if (inFence || line.startsWith('>')) continue;
    const match = /^\/([a-z][a-z-]*)(?:\s+(.*))?$/.exec(line);
    if (match) {
      commands.push({ name: match[1], args: (match[2] || '').trim() });
    }
  }
  return commands;
}

/** `@a b, @c` -> ['a', 'b', 'c'] */
function parseUsers(args) {
  return args
    .split(/[\s,]+/)
    .map((u) => u.replace(/^@/, ''))
    .filter((u) => /^[A-Za-z0-9](?:[A-Za-z0-9-]{0,38})$/.test(u));
}

class Refused extends Error {}

async function run({ github, context, core }) {
  const { owner, repo } = context.repo;
  const comment = context.payload.comment;
  const issue = context.payload.issue;
  const number = issue.number;
  const isPr = Boolean(issue.pull_request);
  const actor = comment.user.login;
  const author = issue.user.login;

  const commands = parseCommands(comment.body);
  // hasOwn, not `in`: `in` also finds inherited names such as `constructor`.
  const known = commands.filter((c) => Object.hasOwn(HANDLERS, c.name));
  if (known.length === 0) return;

  let permission = 'none';
  try {
    const { data } = await github.rest.repos.getCollaboratorPermissionLevel({ owner, repo, username: actor });
    permission = data.permission;
  } catch (error) {
    if (error.status !== 404) throw error;
  }
  const isMember = MEMBER.includes(permission);
  const isOwner = OWNER.includes(permission);

  const ctx = { github, owner, repo, number, isPr, actor, author, isMember, isOwner };
  const refusals = [];
  let done = 0;
  for (const command of known) {
    try {
      await HANDLERS[command.name](ctx, command.args);
      done += 1;
    } catch (error) {
      if (!(error instanceof Refused)) throw error;
      refusals.push(`\`/${command.name}\`: ${error.message}`);
    }
  }

  if (done > 0) {
    await github.rest.reactions.createForIssueComment({ owner, repo, comment_id: comment.id, content: '+1' });
  }
  if (refusals.length > 0) {
    await github.rest.reactions.createForIssueComment({ owner, repo, comment_id: comment.id, content: 'confused' });
    await github.rest.issues.createComment({
      owner,
      repo,
      issue_number: number,
      body: `@${actor} I could not run:\n\n${refusals.map((r) => `- ${r}`).join('\n')}\n\nComment \`/help\` for the list of commands.`,
    });
  }
  core.info(`ran ${done} command(s), refused ${refusals.length}`);
}

function requireMember(ctx) {
  if (!ctx.isMember) throw new Refused('only members of the PsyDian team can use this command.');
}
function requireOwner(ctx) {
  if (!ctx.isOwner) throw new Refused('only maintainers (organisation owners) can use this command.');
}
function requirePr(ctx) {
  if (!ctx.isPr) throw new Refused('this command only works on pull requests.');
}
function notAuthor(ctx) {
  if (ctx.actor === ctx.author) throw new Refused('you cannot use it on your own pull request; someone else has to.');
}

async function addLabel(ctx, name) {
  await ctx.github.rest.issues.addLabels({ owner: ctx.owner, repo: ctx.repo, issue_number: ctx.number, labels: [name] });
}
async function removeLabel(ctx, name) {
  try {
    await ctx.github.rest.issues.removeLabel({ owner: ctx.owner, repo: ctx.repo, issue_number: ctx.number, name });
  } catch (error) {
    if (error.status !== 404) throw error; // the label was not there
  }
}
async function existingLabel(ctx, name) {
  try {
    const { data } = await ctx.github.rest.issues.getLabel({ owner: ctx.owner, repo: ctx.repo, name });
    return data.name;
  } catch (error) {
    if (error.status === 404) throw new Refused(`there is no label called "${name}".`);
    throw error;
  }
}

const HANDLERS = {
  async lgtm(ctx, args) {
    requirePr(ctx);
    requireMember(ctx);
    if (args === 'cancel') return removeLabel(ctx, LGTM);
    notAuthor(ctx);
    return addLabel(ctx, LGTM);
  },

  async approve(ctx, args) {
    requirePr(ctx);
    requireOwner(ctx);
    if (args === 'cancel') return removeLabel(ctx, APPROVED);
    notAuthor(ctx);
    return addLabel(ctx, APPROVED);
  },

  async hold(ctx, args) {
    requireMember(ctx);
    if (args === 'cancel') return removeLabel(ctx, HOLD);
    return addLabel(ctx, HOLD);
  },

  async unhold(ctx) {
    requireMember(ctx);
    return removeLabel(ctx, HOLD);
  },

  async retest(ctx) {
    requirePr(ctx);
    requireMember(ctx);
    const { github, owner, repo, number } = ctx;
    const { data: pr } = await github.rest.pulls.get({ owner, repo, pull_number: number });
    const { data } = await github.rest.actions.listWorkflowRunsForRepo({ owner, repo, head_sha: pr.head.sha, per_page: 50 });
    const failed = data.workflow_runs.filter(
      (r) => r.status === 'completed' && ['failure', 'cancelled', 'timed_out'].includes(r.conclusion),
    );
    if (failed.length === 0) throw new Refused('no failed CI run to re-run for the latest commit.');
    for (const r of failed) {
      await github.rest.actions.reRunWorkflowFailedJobs({ owner, repo, run_id: r.id });
    }
  },

  async assign(ctx, args) {
    requireMember(ctx);
    const users = args ? parseUsers(args) : [ctx.actor];
    if (users.length === 0) throw new Refused('give one or more GitHub usernames, like `/assign @name`.');
    await ctx.github.rest.issues.addAssignees({ owner: ctx.owner, repo: ctx.repo, issue_number: ctx.number, assignees: users });
  },

  async unassign(ctx, args) {
    requireMember(ctx);
    const users = args ? parseUsers(args) : [ctx.actor];
    if (users.length === 0) throw new Refused('give one or more GitHub usernames, like `/unassign @name`.');
    await ctx.github.rest.issues.removeAssignees({ owner: ctx.owner, repo: ctx.repo, issue_number: ctx.number, assignees: users });
  },

  async label(ctx, args) {
    requireMember(ctx);
    if (!args) throw new Refused('give a label name, like `/label bug`.');
    const name = await existingLabel(ctx, args);
    if (RESERVED.includes(name)) throw new Refused(`"${name}" is set by its own command, not by /label.`);
    return addLabel(ctx, name);
  },

  async 'remove-label'(ctx, args) {
    requireMember(ctx);
    if (!args) throw new Refused('give a label name, like `/remove-label bug`.');
    const name = await existingLabel(ctx, args);
    if (RESERVED.includes(name)) throw new Refused(`"${name}" is removed by its own command, not by /remove-label.`);
    return removeLabel(ctx, name);
  },

  async close(ctx) {
    if (!ctx.isMember && ctx.actor !== ctx.author) throw new Refused('only members or the author can close this.');
    await ctx.github.rest.issues.update({ owner: ctx.owner, repo: ctx.repo, issue_number: ctx.number, state: 'closed' });
  },

  async reopen(ctx) {
    if (!ctx.isMember && ctx.actor !== ctx.author) throw new Refused('only members or the author can reopen this.');
    await ctx.github.rest.issues.update({ owner: ctx.owner, repo: ctx.repo, issue_number: ctx.number, state: 'open' });
  },

  async help(ctx) {
    await ctx.github.rest.issues.createComment({
      owner: ctx.owner,
      repo: ctx.repo,
      issue_number: ctx.number,
      body: `Commands you can use in a comment, one per line:\n\n${HELP}`,
    });
  },
};

module.exports = { run, parseCommands, parseUsers, HANDLERS, LGTM, APPROVED, HOLD };
