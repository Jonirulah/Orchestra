export default {
  'imagepaste.pasted': 'Image pasted ({w}×{h})',
  'imagepaste.uploading': 'Uploading image to {host}…',
  'imagepaste.failed': 'Could not paste the image: {error}',
  'imagepaste.uploadFailed': 'Could not upload the image: {error}',
  'imagepaste.staleDest': 'Not uploaded: this pane is still connected to the old address of {host}. Restart it to paste images there.',
  'imagepaste.notTyped': 'Image uploaded to {host} as {path}. The pane changed meanwhile, so the path was not typed.',
  'imagepaste.tooLarge': 'Image too large ({mb} MB; the limit is 25 MB)',
  'imagepaste.sshAlias': 'Pasting images is not available in panes opened from ~/.ssh/config: add the host to Orchestra to upload them.',
  'imagepaste.noDrop': 'Dropping files needs the WebView2 runtime (not available here).',
} as const;
