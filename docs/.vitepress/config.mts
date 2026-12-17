import { defineConfig } from 'vitepress'
import { withMermaid } from 'vitepress-plugin-mermaid'
import architecture from './sidebar-architecture.mjs'
import porting from './sidebar-porting.mjs'
import project from './sidebar-project.mjs'
import zhSidebar from './sidebar-zh.mjs'
import zhTwSidebar from './sidebar-zh-tw.mjs'

export default withMermaid(defineConfig({
  lang: 'en-US',
  title: 'Romacs for Windows',
  description: 'A progressive guide to Romacs architecture and native Windows design.',
  base: '/romacs-windows/',
  head: [['link', { rel: 'icon', type: 'image/svg+xml', href: '/romacs-windows/favicon.svg' }]],
  cleanUrls: true,
  lastUpdated: true,
  locales: {
    root: {
      label: 'English',
      lang: 'en-US'
    },
    zh: {
      label: '简体中文',
      lang: 'zh-CN',
      title: 'Romacs for Windows',
      description: '循序渐进的 Romacs 架构与原生 Windows 设计指南。',
      markdown: {
        container: {
          tipLabel: '提示',
          warningLabel: '警告',
          dangerLabel: '危险',
          infoLabel: '信息',
          detailsLabel: '详细信息'
        },
        codeCopyButton: {
          tooltipText: '复制代码',
          copiedText: '已复制'
        }
      },
      themeConfig: {
        nav: [
          { text: '架构', link: '/zh/architecture/' },
          { text: '移植设计', link: '/zh/porting/' },
          { text: '下载', link: '/zh/download/' }
        ],
        sidebar: zhSidebar,
        editLink: {
          pattern: 'https://github.com/fatfingererr/romacs-windows/edit/docs/windows/docs/:path',
          text: '在 GitHub 上编辑此页'
        },
        lastUpdated: {
          text: '最后更新于',
          formatOptions: {
            dateStyle: 'medium',
            timeStyle: 'short',
            forceLocale: 'zh-CN'
          }
        },
        docFooter: { prev: '上一页', next: '下一页' },
        langMenuLabel: '更改语言',
        navMenuLabel: '主导航',
        mobileMenuLabel: '菜单',
        sidebarMenuLabel: '菜单',
        returnToTopLabel: '返回顶部',
        darkModeSwitchLabel: '外观',
        lightModeSwitchTitle: '切换到浅色模式',
        darkModeSwitchTitle: '切换到深色模式',
        skipToContentLabel: '跳转到正文',
        footer: {
          message: 'Romacs 是 GNU Emacs 的修改版本，采用 GPL-3.0-or-later 许可证。',
          copyright: '原生 Windows 设计文档。与 FSF 或 GNU Project 无隶属关系。'
        }
      }
    },
    'zh-tw': {
      label: '繁體中文',
      lang: 'zh-TW',
      title: 'Romacs for Windows',
      description: '循序漸進的 Romacs 架構與原生 Windows 設計指南。',
      markdown: {
        container: {
          tipLabel: '提示',
          warningLabel: '警告',
          dangerLabel: '危險',
          infoLabel: '資訊',
          detailsLabel: '詳細資訊'
        },
        codeCopyButton: {
          tooltipText: '複製程式碼',
          copiedText: '已複製'
        }
      },
      themeConfig: {
        nav: [
          { text: '架構', link: '/zh-tw/architecture/' },
          { text: '移植設計', link: '/zh-tw/porting/' },
          { text: '下載', link: '/zh-tw/download/' }
        ],
        sidebar: zhTwSidebar,
        editLink: {
          pattern: 'https://github.com/fatfingererr/romacs-windows/edit/docs/windows/docs/:path',
          text: '在 GitHub 上編輯此頁'
        },
        lastUpdated: {
          text: '最後更新時間',
          formatOptions: {
            dateStyle: 'medium',
            timeStyle: 'short',
            forceLocale: 'zh-TW'
          }
        },
        docFooter: { prev: '上一頁', next: '下一頁' },
        langMenuLabel: '變更語言',
        navMenuLabel: '主導覽',
        mobileMenuLabel: '選單',
        sidebarMenuLabel: '選單',
        returnToTopLabel: '回到頂端',
        darkModeSwitchLabel: '外觀',
        lightModeSwitchTitle: '切換至淺色模式',
        darkModeSwitchTitle: '切換至深色模式',
        skipToContentLabel: '跳至主要內容',
        footer: {
          message: 'Romacs 是 GNU Emacs 的修改版本，採用 GPL-3.0-or-later 授權條款。',
          copyright: '原生 Windows 設計文件。與 FSF 或 GNU Project 無從屬關係。'
        }
      }
    }
  },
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
      { text: 'Download', link: '/download/' }
    ],
    sidebar: [...architecture, ...porting, ...project],
    socialLinks: [
      { icon: 'github', link: 'https://github.com/fatfingererr/romacs-windows' }
    ],
    editLink: {
      pattern: 'https://github.com/fatfingererr/romacs-windows/edit/docs/windows/docs/:path',
      text: 'Edit this page on GitHub'
    },
    search: {
      provider: 'local',
      options: {
        locales: {
          zh: {
            translations: {
              button: {
                buttonText: '搜索文档',
                buttonAriaLabel: '搜索文档'
              },
              modal: {
                noResultsText: '无法找到相关结果',
                resetButtonTitle: '清除查询条件',
                footer: {
                  selectText: '选择',
                  navigateText: '切换',
                  closeText: '关闭'
                }
              }
            }
          },
          'zh-tw': {
            translations: {
              button: {
                buttonText: '搜尋文件',
                buttonAriaLabel: '搜尋文件'
              },
              modal: {
                noResultsText: '找不到相關結果',
                resetButtonTitle: '清除搜尋條件',
                footer: {
                  selectText: '選取',
                  navigateText: '切換',
                  closeText: '關閉'
                }
              }
            }
          }
        }
      }
    },
    outline: false,
    footer: {
      message: 'Romacs is a modified version of GNU Emacs, licensed under GPL-3.0-or-later.',
      copyright: 'Native Windows design documentation. Not affiliated with the FSF or GNU Project.'
    }
  }
}))
