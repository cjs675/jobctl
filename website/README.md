# jobctl.systems

The landing page builds separately from the Mintlify site in [docs](../docs).
Use Node.js 24 and run these commands inside `website/`.

```sh
npm ci --ignore-scripts
npm run dev
```

To check the production output, run `npm run build` and then `npm run preview`.

## Publishing

The [Website workflow](../.github/workflows/website.yml) builds the static site on pull requests. A push to `main` that changes `website/` or its workflow deploys `website/dist/` to GitHub Pages. To redeploy, run **Website** manually on `main`.

The Pages custom domain is `jobctl.systems`. Cloudflare flattens the DNS-only apex CNAME pointing to `cjs675.github.io`. GitHub Pages handles TLS. The separate `docs.jobctl.systems` record points to Mintlify.

## Editor navigation

[Editor.astro](src/components/Editor.astro) renders the explorer and file tabs from [project.ts](src/project.ts). Each file has a real URL in [pages](src/pages). Use Ctrl+K or Cmd+K to search. Arrow keys move through matching files, Enter opens a result and Escape returns to the editor.

## Themes

The site defaults to Gruvbox Light. Press **t** or click the palette in the rail or status bar. Type to filter, then preview with ↑/↓, Tab/Shift+Tab, or **j**/**k** when the filter is empty. Enter or a tap saves the choice in this browser. Escape cancels. Existing Mint and Dracula preferences still work.

The [picker](src/components/ThemePicker.astro) follows the [terminal picker](../src/ui/picker.rs). The nine terminal themes have web equivalents, including an ANSI-style Terminal palette. The website adds Gruvbox Light. The [theme colors](src/themes.css) drive both the sample strips and editor. From left to right, each strip shows the page, selection, foreground, primary accent and secondary accent. Keep `--accent` and `--bright` in six-digit hex for the WebGL ribbon. The dot on the pixel wordmark uses the same accent as the active file and primary action.

Newsreader sets the page titles. JetBrains Mono carries the editor, task board and commands. Both fonts use local Latin subsets.

With the preview running, test desktop and touch interactions from `website/` using Python Playwright and Chromium. Run `python3 tests/themes.py http://127.0.0.1:4321/`, adjusting the port to match the preview.

## Release checks

- Update `release` in [project.ts](src/project.ts) and both feature lists in [roadmap.astro](src/pages/roadmap.astro) when a release is published. The Cargo version on main can be ahead of the release.
- Compare [the walkthrough](src/components/Handoff.astro) with the [manual handoff](../docs/quickstart.md). Test the commands in a fresh `JOBCTL_HOME`.
- Check the worker names and count against [worker backends](../docs/workers.md). The silent MP4 and social preview come from [the dashboard recording](../docs/images/dashboard.gif).
- Test the command copy button, all four walkthrough steps by keyboard, video playback, narrow screens and reduced motion. Check that the docs and release links work.

## Frontend choices

[Astro](https://docs.astro.build/en/concepts/islands/) builds the page and inlines only the SVGs we use. [Eleventy](https://www.11ty.dev/) would also suit a static page. Astro lets the walkthrough, styles and small browser scripts live together. [SvelteKit](https://svelte.dev/docs/kit/adapter-static) would be worth revisiting if the demo grows into a stateful application.

A WebGL 2 vertex shader projects the [terminal ribbon](../src/ui/motion.rs) as rows of dots. It pauses offscreen and starts paused for reduced motion. The wordmark, copy and navigation remain available without WebGL. The walkthrough uses native radio controls, so it also works without JavaScript. Keep interactive content in HTML unless a future [HTML-in-Canvas effect](https://developer.chrome.com/docs/web-platform/html-in-canvas) has a tested fallback.

For more complex scenes, [OGL](https://github.com/oframe/ogl) provides WebGL helpers and [Motion](https://motion.dev/docs/animate) can coordinate DOM animations. Neither is needed for the current single pass. For design reviews, [Impeccable](https://github.com/pbakaus/impeccable) covers visual critique and polish. [Chrome's Modern Web Guidance](https://github.com/GoogleChrome/modern-web-guidance-src) covers compatibility and performance.

The npm overrides keep SVGO's selector dependencies on patched releases. Revisit them when upgrading Astro or SVGO. The self-hosted fonts and icons have [separate licenses](public/third-party-licenses.txt).
