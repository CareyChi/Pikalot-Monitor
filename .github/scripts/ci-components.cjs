function touchesComponent(component, path) {
  if (path.startsWith('docs/') || path.endsWith('.md')) return false;
  if (path.startsWith('agent/protocol/') || ['script/manager.rs', 'script/online.sh', 'script/github.rs'].includes(path)) return true;
  if (component === 'master') return path.startsWith('master/') || path.startsWith('web/');
  if (component === 'agent') return path.startsWith('agent/') || path === 'script/online.ps1';
  throw new Error(`未知组件：${component}`);
}

module.exports = { touchesComponent };
