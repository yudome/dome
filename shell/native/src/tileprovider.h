#pragma once

#include <QQuickAsyncImageProvider>

class TileProvider : public QQuickAsyncImageProvider {
public:
	QQuickImageResponse *requestImageResponse(const QString &id, const QSize &requestedSize) override;
};
