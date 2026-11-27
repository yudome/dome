#include "tileprovider.h"

#include <QMutex>
#include <QQuickTextureFactory>
#include <QQuickWindow>
#include <QRunnable>
#include <QThreadPool>
#include <QUrl>

#include <cstdio>
#include <cstring>
#include <sys/socket.h>
#include <sys/un.h>
#include <unistd.h>

namespace {

QImage fetch(const QString &path, QSize size) {
	const QByteArray dir = qgetenv("XDG_RUNTIME_DIR");
	const QByteArray where = (dir.isEmpty() ? QByteArray("/tmp") : dir) + "/yudaemond-tiles.sock";
	sockaddr_un address{};
	address.sun_family = AF_UNIX;
	if (where.size() >= qsizetype(sizeof address.sun_path))
		return {};
	std::memcpy(address.sun_path, where.constData(), where.size());

	const int fd = ::socket(AF_UNIX, SOCK_STREAM | SOCK_CLOEXEC, 0);
	if (fd < 0)
		return {};
	const timeval timeout{5, 0};
	::setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout, sizeof timeout);

	QImage out;
	const QByteArray line = QByteArray::number(size.width()) + ' ' + QByteArray::number(size.height()) + ' ' + path.toUtf8() + '\n';
	if (::connect(fd, reinterpret_cast<sockaddr *>(&address), sizeof address) == 0 && ::write(fd, line.constData(), line.size()) == line.size()) {
		char head[32];
		int used = 0;
		while (used < int(sizeof head) - 1 && ::read(fd, head + used, 1) == 1 && head[used] != '\n')
			used++;
		head[used] = 0;

		int w = 0;
		int h = 0;
		if (std::sscanf(head, "%d %d", &w, &h) == 2 && w == size.width() && h == size.height()) {
			QImage image(w, h, QImage::Format_RGBA8888);
			auto *cursor = reinterpret_cast<char *>(image.bits());
			qsizetype left = image.sizeInBytes();
			while (left > 0) {
				const ssize_t got = ::read(fd, cursor, left);
				if (got <= 0)
					break;
				cursor += got;
				left -= got;
			}
			if (left == 0)
				out = image;
		}
	}
	::close(fd);
	return out;
}

class TileTexture : public QQuickTextureFactory {
public:
	TileTexture(QImage image, QString path) : m_image(std::move(image)), m_path(std::move(path)), m_size(m_image.size()) {}

	QSGTexture *createTexture(QQuickWindow *window) const override {
		const QImage image = take();
		return image.isNull() ? nullptr : window->createTextureFromImage(image);
	}

	QSize textureSize() const override { return m_size; }
	int textureByteCount() const override { return m_size.width() * m_size.height() * 4; }

	QImage image() const override {
		QMutexLocker lock(&m_mutex);
		return m_image.isNull() ? fetch(m_path, m_size) : m_image;
	}

private:
	QImage take() const {
		QMutexLocker lock(&m_mutex);
		if (m_image.isNull())
			return fetch(m_path, m_size);
		return std::exchange(m_image, QImage());
	}

	mutable QMutex m_mutex;
	mutable QImage m_image;
	QString m_path;
	QSize m_size;
};

class TileResponse : public QQuickImageResponse, public QRunnable {
public:
	TileResponse(QString path, QSize size) : m_path(std::move(path)), m_size(size) { setAutoDelete(false); }

	void run() override {
		m_image = fetch(m_path, m_size);
		m_failed = m_image.isNull();
		emit finished();
	}

	QQuickTextureFactory *textureFactory() const override {
		if (m_image.isNull())
			return nullptr;
		return new TileTexture(std::exchange(m_image, QImage()), m_path);
	}

	QString errorString() const override { return m_failed ? QStringLiteral("no tile for ") + m_path : QString(); }

private:
	QString m_path;
	QSize m_size;
	mutable QImage m_image;
	bool m_failed = false;
};

}

QQuickImageResponse *TileProvider::requestImageResponse(const QString &id, const QSize &) {
	const qsizetype slash = id.indexOf('/');
	const QStringList size = id.left(slash).split('x');
	const QSize want = size.size() == 2 ? QSize(size[0].toInt(), size[1].toInt()) : QSize();
	const QString path = QUrl::fromPercentEncoding(id.mid(slash + 1).toUtf8());
	auto *response = new TileResponse(path, want.boundedTo(QSize(4096, 4096)));
	if (slash > 0 && !want.isEmpty())
		QThreadPool::globalInstance()->start(response);
	else
		QMetaObject::invokeMethod(response, [response] { emit response->finished(); }, Qt::QueuedConnection);
	return response;
}
