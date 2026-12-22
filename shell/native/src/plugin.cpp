#include "plugin.h"

#include <QQmlEngine>
#include "gridsource.h"
#include "shadowtexture.h"
#include "tileprovider.h"

void YudaeNativePlugin::registerTypes(const char *uri) {
	qmlRegisterType<GridSource>(uri, 1, 0, "GridSource");
	qmlRegisterType<ShadowTexture>(uri, 1, 0, "ShadowTexture");
	qmlRegisterType(QUrl(QStringLiteral("qrc:/yudae/video/WallVideo.qml")), uri, 1, 0, "WallVideo");
}

void YudaeNativePlugin::initializeEngine(QQmlEngine *engine, const char *) {
	if (!engine->imageProvider(QStringLiteral("tile")))
		engine->addImageProvider(QStringLiteral("tile"), new TileProvider);
}
