import './style.css'
import { defineTheme } from '../../theme-sdk'
import DetailExtra from './DetailExtra.vue'
import Footer from './Footer.vue'
import NodeCard from './NodeCard.vue'

export default defineTheme({
  slots: {
    NodeCard,
    DetailExtra,
    Footer,
  },
})
