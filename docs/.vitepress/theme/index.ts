import DefaultTheme from 'vitepress/theme'
import ArchifyDiagram from './components/ArchifyDiagram.vue'

export default {
  extends: DefaultTheme,
  enhanceApp({ app }) {
    app.component('ArchifyDiagram', ArchifyDiagram)
  },
}
