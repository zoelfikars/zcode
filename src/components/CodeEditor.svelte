<script module lang="ts">
  import { Compartment } from '@codemirror/state';
  const language = new Compartment();
  const wrap = new Compartment();
</script>

<script lang="ts">
  import { indentWithTab } from '@codemirror/commands';
  import { LanguageDescription } from '@codemirror/language';
  import { languages } from '@codemirror/language-data';
  import { EditorState } from '@codemirror/state';
  import { oneDark } from '@codemirror/theme-one-dark';
  import { keymap } from '@codemirror/view';
  import { basicSetup, EditorView } from 'codemirror';
  import { editor, type Tab } from '../lib/editor.svelte';

  let { folder, tab }: { folder: string; tab: Tab } = $props();

  function mount(parent: HTMLElement) {
    const current = tab;
    let wrapped = false;
    let view: EditorView | null = null;
    if (!current.state) {
      current.state = EditorState.create({
        doc: current.base,
        extensions: [
          basicSetup,
          oneDark,
          language.of([]),
          wrap.of([]),
          keymap.of([
            { key: 'Mod-s', preventDefault: true, run: () => (void editor.save(folder, current), true) },
            { key: 'Mod-w', preventDefault: true, run: () => (current.dirty || editor.close(folder, current.path), true) },
            indentWithTab,
            { key: 'Alt-z', preventDefault: true, run: () => { wrapped = !wrapped; view?.dispatch({ effects: wrap.reconfigure(wrapped ? EditorView.lineWrapping.of(true) : EditorView.lineWrapping.of(false)) }); return true; } },
          ]),
          EditorView.updateListener.of((u) => {
            current.state = u.state;
            if (u.docChanged) current.dirty = !u.state.doc.eq(current.savedDoc);
          }),
        ],
      });
      current.savedDoc = current.state.doc;
    }
    view = new EditorView({ state: current.state, parent });
    const found = LanguageDescription.matchFilename(languages, current.path.slice(current.path.lastIndexOf('/') + 1));
    found?.load().then((support) => view.dom.isConnected && view.dispatch({ effects: language.reconfigure(support) }));
    view.focus();
    return { destroy: () => view.destroy() };
  }
</script>

<div class="code" use:mount></div>
