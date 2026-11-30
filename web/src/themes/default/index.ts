import './style.css'
import { defineTheme } from '../../theme-sdk'
import DetailExtra from './DetailExtra.vue'
import NodeCard from './NodeCard.vue'
import Overview from './Overview.vue'

export default defineTheme({
  slots: {
    NodeCard,
    Overview,
    DetailExtra,
  },
})
