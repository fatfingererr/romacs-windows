import { defineConfig } from 'vitepress'

export default defineConfig({
  title: 'Romacs for Windows',
  description: 'Romacs architecture and native Windows porting documentation.',
  base: '/romacs-windows/',
  cleanUrls: true,
  lastUpdated: true,
  themeConfig: {
    nav: [
      { text: 'Architecture', link: '/architecture/' },
      { text: 'Porting', link: '/porting/' },
      { text: 'Download', link: '/download' },
      { text: 'Git Workflow', link: '/development/git-workflow' }
    ],
    sidebar: [
      {
        text: 'Architecture',
        items: [
          { text: 'Overview', link: '/architecture/' },
          { text: 'Runtime and Lisp Machine', link: '/architecture/runtime' },
          { text: 'Display and Rendering', link: '/architecture/rendering' },
          { text: 'Concurrency and Responsiveness', link: '/architecture/concurrency' },
          { text: 'Process and Service Boundaries', link: '/architecture/services' },
          { text: 'Architectural Invariants', link: '/architecture/invariants' },
          { text: 'Repository Map', link: '/architecture/repository-map' }
        ]
      },
      {
        text: 'Porting',
        items: [
          { text: 'Overview and Principles', link: '/porting/' },
          { text: 'Foundation — Tasks 001–006', link: '/porting/foundation' },
          { text: 'Runtime — Tasks 007–010', link: '/porting/runtime' },
          { text: 'Editor — Task 011', link: '/porting/editor' },
          { text: 'Processes and Hardening', link: '/porting/processes' },
          { text: 'Agents and Local Services', link: '/porting/agents' }
        ]
      },
      {
        text: 'Project',
        items: [
          { text: 'Download and Verification', link: '/download' },
          { text: 'Docs-only Git Workflow', link: '/development/git-workflow' }
        ]
      }
    ],
    socialLinks: [
      { icon: 'github', link: 'https://github.com/fatfingererr/romacs-windows' }
    ],
    editLink: {
      pattern: 'https://github.com/fatfingererr/romacs-windows/edit/docs/windows/docs/:path',
      text: 'Edit this page on GitHub'
    },
    search: {
      provider: 'local'
    },
    outline: [2, 3],
    footer: {
      message: 'Romacs is a modified version of GNU Emacs, licensed under GPL-3.0-or-later.',
      copyright: 'Native Windows port documentation. Not affiliated with the FSF or GNU Project.'
    }
  }
})
