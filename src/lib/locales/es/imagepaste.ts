export default {
  'imagepaste.pasted': 'Imagen pegada ({w}×{h})',
  'imagepaste.uploading': 'Subiendo la imagen a {host}…',
  'imagepaste.failed': 'No se pudo pegar la imagen: {error}',
  'imagepaste.uploadFailed': 'No se pudo subir la imagen: {error}',
  'imagepaste.staleDest': 'No se ha subido: este panel sigue conectado a la dirección anterior de {host}. Reinícialo para pegar imágenes allí.',
  'imagepaste.notTyped': 'Imagen subida a {host} como {path}. El panel cambió mientras tanto, así que la ruta no se ha escrito.',
  'imagepaste.tooLarge': 'Imagen demasiado grande ({mb} MB; el límite es 25 MB)',
  'imagepaste.sshAlias': 'Pegar imágenes no está disponible en paneles abiertos desde ~/.ssh/config: añade el host a Orchestra para poder subirlas.',
  'imagepaste.noDrop': 'Soltar archivos necesita el runtime de WebView2 (no disponible aquí).',
} as const;
