<script lang="ts">
  import { api, errText } from '../lib/api';
  import { store } from '../lib/store.svelte';
  import type { Skill, SkillRepo } from '../lib/types';

  const folder = store.active?.folder || null;

  let list = $state.raw<Skill[]>([]);
  let adding = $state(false);
  let name = $state('');
  let description = $state('');
  let body = $state('');
  let scope = $state<'project' | 'global'>(folder ? 'project' : 'global');
  let error = $state('');

  const load = () => api.listSkills(folder).then((l) => (list = l)).catch((e) => (error = errText(e)));
  load();

  // pasang dari repository GitHub / Git
  let repo = $state('');
  let finding = $state(false);
  let found = $state<SkillRepo | null>(null);
  let picked = $state<string[]>([]);
  let note = $state('');

  async function find(e: SubmitEvent) {
    e.preventDefault();
    error = note = '';
    finding = true;
    try {
      found = await api.findSkills(repo);
      picked = found.skills.map((s) => s.path);
    } catch (err) {
      error = errText(err);
    } finally {
      finding = false;
    }
  }

  function dropFound() {
    if (found) api.discardSkills(found.id).catch(() => {});
    found = null;
  }

  async function install() {
    if (!found) return;
    error = '';
    try {
      const done = await api.installSkills(folder, scope, found.id, picked);
      note = `Installed: ${done.join(', ')}`;
      dropFound();
      repo = '';
      await load();
    } catch (err) {
      error = errText(err);
    }
  }

  const close = () => {
    dropFound();
    store.showSkills = false;
  };

  async function create(e: SubmitEvent) {
    e.preventDefault();
    error = '';
    try {
      await api.createSkill(folder, scope, name, description, body);
      name = description = body = '';
      adding = false;
      await load();
    } catch (err) {
      error = errText(err);
    }
  }
</script>

<svelte:window onkeydown={(e) => e.key === 'Escape' && close()} />

<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_static_element_interactions -->
<div class="overlay" onclick={close}>
  <div class="dialog cmds" role="dialog" aria-labelledby="sk-t" tabindex="-1" onclick={(e) => e.stopPropagation()}>
    <header><h2 id="sk-t">Skills</h2><button class="x" onclick={close} aria-label="Close">✕</button></header>
    <p>A skill is a how-to the model reads <b>only when it needs it</b>: how to release this app, your review checklist, house style. You just ask normally; the model sees each skill’s description and loads the matching one.</p>
    <dl class="rules">
      <dt>Skill or command?</dt><dd>A <code>/command</code> is a prompt <b>you</b> send. A skill is picked up by <b>the model</b> on its own.</dd>
      <dt>Where</dt><dd><code>.zcode/skills/&lt;name&gt;/SKILL.md</code> (or <code>.claude/skills</code>), in the project or your home folder. Extra files can sit next to it.</dd>
      <dt>Needs</dt><dd>A project session with tools turned on.</dd>
    </dl>

    <h3>Your skills</h3>
    {#each list as s (s.name)}
      <div class="crow"><code>{s.name}</code><span class="cdesc">{s.description}<small class="muted">{s.path}</small></span><span class="mscope">{s.scope}</span></div>
    {:else}
      <p class="muted">None yet.</p>
    {/each}

    <h3>Install from GitHub</h3>
    {#if found}
      <p class="muted small">Found {found.skills.length} skill{found.skills.length === 1 ? '' : 's'} in <code>{repo}</code>. Pick the ones to install.</p>
      {#each found.skills as s (s.path)}
        <label class="crow">
          <input type="checkbox" checked={picked.includes(s.path)}
            onchange={(e) => (picked = e.currentTarget.checked ? [...picked, s.path] : picked.filter((p) => p !== s.path))} />
          <code>{s.name}</code><span class="cdesc">{s.description}<small class="muted">{s.path || '(repository root)'}</small></span>
        </label>
      {/each}
      <label>Save to
        <select bind:value={scope}>
          {#if folder}<option value="project">This project</option>{/if}
          <option value="global">All projects (home folder)</option>
        </select>
      </label>
      <div class="arow">
        <button type="button" onclick={dropFound}>Cancel</button>
        <button class="primary" disabled={!picked.length} onclick={install}>Install {picked.length} skill{picked.length === 1 ? '' : 's'}</button>
      </div>
    {:else}
      <form onsubmit={find}>
        <label>Repository
          <input bind:value={repo} placeholder="owner/repo or a Git URL" autocomplete="off" spellcheck="false" disabled={finding} />
        </label>
        <p class="muted small">A GitHub <code>owner/repo</code> or a Git repository URL (https or ssh; private repos use your git credentials). Every folder with a <code>SKILL.md</code> is offered.</p>
        <div class="arow"><button class="primary" type="submit" disabled={!repo.trim() || finding}>{finding ? 'Fetching…' : 'Find skills'}</button></div>
      </form>
    {/if}
    {#if note}<p class="muted">{note}</p>{/if}

    {#if adding}
      <form onsubmit={create}>
        <label>Name<input bind:value={name} placeholder="release" autocomplete="off" spellcheck="false" /></label>
        <label>When should the model use it?<input bind:value={description} placeholder="Use when asked to release or publish a new version" /></label>
        <label>Instructions<textarea bind:value={body} rows="6" placeholder={'1. Run the tests\n2. Bump the version in package.json\n3. …'}></textarea></label>
        <label>Save to
          <select bind:value={scope}>
            {#if folder}<option value="project">This project</option>{/if}
            <option value="global">All projects (home folder)</option>
          </select>
        </label>
        {#if error}<p class="warn">{error}</p>{/if}
        <div class="arow">
          <button type="button" onclick={() => (adding = false)}>Cancel</button>
          <button class="primary" type="submit" disabled={!name || !description.trim() || !body.trim()}>Create skill</button>
        </div>
      </form>
    {:else}
      {#if error}<p class="warn">{error}</p>{/if}
      <button onclick={() => (adding = true)}>+ New skill</button>
    {/if}
  </div>
</div>
