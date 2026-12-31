export const github = 'https://github.com/cjs675/jobctl';
export const docs = 'https://docs.jobctl.systems';
export const release = 'v0.3.0';
export const files = [
  { name: 'README.md', href: '/', icon: 'info', format: 'Markdown', title: 'Many agents. One terminal.' },
  { name: 'quickstart.sh', href: '/quickstart/', icon: 'terminal', format: 'Shell', title: 'Your first handoff' },
  { name: 'workers.toml', href: '/workers/', icon: 'config', format: 'TOML', title: 'Worker backends' },
  { name: 'roadmap.md', href: '/roadmap/', icon: 'flag', format: 'Markdown', title: 'Releases and roadmap' },
] as const;
export const guides = [
  ['install.md', '/install'], ['docker.md', '/install#run-with-docker'],
  ['dashboard.md', '/dashboard'], ['worktrees.md', '/worktrees'],
  ['review.md', '/review'], ['cli.md', '/cli'], ['troubleshooting.md', '/troubleshooting'],
].map(([name, path]) => ({ name, href: docs + path }));
export const links = [
  { name: 'GitHub', href: github, icon: 'github' },
  { name: 'Releases', href: github + '/releases', icon: 'tag' },
  { name: 'Container image', href: 'https://github.com/users/cjs675/packages/container/package/jobctl', icon: 'packageIcon' },
] as const;
