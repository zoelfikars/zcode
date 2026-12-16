<script lang="ts">
  import { store } from '../lib/store.svelte';
  import Icon from './Icon.svelte';

  let { questions }: { questions: { question: string; options?: string[] }[] } = $props();

  const CUSTOM = -1;
  let picked = $state<number[]>([]);
  let custom = $state<string[]>([]);

  const answerOf = (i: number) => (picked[i] === CUSTOM ? custom[i]?.trim() : questions[i].options?.[picked[i]]);
  const ready = $derived(questions.every((_, i) => answerOf(i)));
  const letter = (n: number) => String.fromCharCode(97 + n);

  function send(e: SubmitEvent) {
    e.preventDefault();
    if (ready) store.respond({ answer: questions.map((q, i) => `${i + 1}. ${q.question}\nAnswer: ${answerOf(i)}`).join('\n\n') });
  }
</script>

<form class="perm" aria-label="Question from the model" onsubmit={send}>
  <div class="ph"><Icon name="chat" size={15} /> <b>The model has {questions.length > 1 ? 'some questions' : 'a question'}</b></div>
  <div class="pb">
    {#each questions as q, i}
      <fieldset class="ask">
        <legend>{i + 1}. {q.question}</legend>
        {#each q.options ?? [] as option, n}
          <label><input type="radio" name="q{i}" checked={picked[i] === n} onchange={() => (picked[i] = n)} /> <span>{letter(n)}. {option}</span></label>
        {/each}
        <label>
          <input type="radio" name="q{i}" checked={picked[i] === CUSTOM} onchange={() => (picked[i] = CUSTOM)} />
          <span>{letter(q.options?.length ?? 0)}.</span>
          <input class="own" placeholder="Your own answer" bind:value={custom[i]} onfocus={() => (picked[i] = CUSTOM)} oninput={() => (picked[i] = CUSTOM)} />
        </label>
      </fieldset>
    {/each}
  </div>
  <div class="pa">
    <button class="primary" disabled={!ready}>Send answer</button>
    <button type="button" onclick={() => store.respond('deny')}>Skip</button>
  </div>
</form>
