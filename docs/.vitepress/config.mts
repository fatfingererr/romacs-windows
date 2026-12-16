import { defineConfig } from 'vitepress'
import { withMermaid } from 'vitepress-plugin-mermaid'
import architecture from './sidebar-architecture.mjs'
import porting from './sidebar-porting.mjs'
import project from './sidebar-project.mjs'

export default withMermaid(defineConfig({
  title: 'Romacs for Windows',
  description: 'A progressive guide to Romacs architecture and native Windows design.',
  base: '/romacs-windows/',
  cleanUrls: true,
  lastUpdated: true,
  mermaid: {
    securityLevel: 'strict',
    flowchart: { curve: 'basis', htmlLabels: true },
    sequence: { useMaxWidth: true }
  },
  mermaidPlugin: {
    class: 'mermaid'
  },
  themeConfig: {
    nav: [
      { text: 'Architecture', link: '/architecture/' },
      { text: 'Porting', link: '/porting/' },
      { text: 'Download', link: '/download/' },
      { text: 'Git Workflow', link: '/development/git-workflow/' }
    ],
    sidebar: [...architecture, ...porting, ...project],
    socialLinks: [
      { icon: 'github', link: 'https://github.com/fatfingererr/romacs-windows' }
    ],
    editLink: {
      pattern: 'https://github.com/fatfingererr/romacs-windows/edit/docs/windows/docs/:path',
      text: 'Edit this page on GitHub'
    },
    search: { provider: 'local' },
    outline: false,
    footer: {
      message: 'Romacs is a modified version of GNU Emacs, licensed under GPL-3.0-or-later.',
      copyright: 'Native Windows design documentation. Not affiliated with the FSF or GNU Project.'
    }
  }
}))
