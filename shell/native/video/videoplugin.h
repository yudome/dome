#pragma once

#include <QtQml/QQmlExtensionPlugin>
#include "wallvideo.h"

class YudaeVideoPlugin : public QQmlExtensionPlugin {
	Q_OBJECT
	Q_PLUGIN_METADATA(IID QQmlExtensionInterface_iid)

public:
	void registerTypes(const char *uri) override {
		qmlRegisterType<WallVideo>(uri, 1, 0, "WallVideo");
	}
};
