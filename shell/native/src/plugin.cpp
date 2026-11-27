#include "plugin.h"

#include <QQmlEngine>
#include "gridsource.h"
#include "shadowtexture.h"
#include "tileprovider.h"
#include "vmdisplay.h"
#include "wallvideo.h"

void YudaeNativePlugin::registerTypes(const char *uri) {
	qmlRegisterType<GridSource>(uri, 1, 0, "GridSource");
	qmlRegisterType<ShadowTexture>(uri, 1, 0, "ShadowTexture");
	qmlRegisterType<VmDisplay>(uri, 1, 0, "VmDisplay");
	qmlRegisterType<WallVideo>(uri, 1, 0, "WallVideo");
}

void YudaeNativePlugin::initializeEngine(QQmlEngine *engine, const char *) {
	if (!engine->imageProvider(QStringLiteral("tile")))
		engine->addImageProvider(QStringLiteral("tile"), new TileProvider);
}
