#include "gridsource.h"

#include <QFile>
#include <QQuickWindow>
#include <QRunnable>
#include <QSGTexture>
#include <QSGTextureProvider>
#include <QtEndian>

namespace {

constexpr quint32 kMagic = 0x44524759;
constexpr quint8 kVersion = 1;
constexpr int kHeader = 22;
constexpr int kCell = 12;
constexpr int kMaxCols = 512;
constexpr int kMaxRows = 256;
constexpr quint32 kDefaultBg = 0xffffffffu;
const char *const kAtlases[] = { "ascii8", "mono" };

class Cleanup : public QRunnable {
public:
	explicit Cleanup(QObject *object) : m_object(object) {}
	void run() override { delete m_object; }

private:
	QObject *m_object;
};

}

class GridTexture : public QSGTextureProvider {
public:
	~GridTexture() override { delete m_texture; }
	QSGTexture *texture() const override { return m_texture; }

	void swap(QSGTexture *next) {
		QSGTexture *old = m_texture;
		m_texture = next;
		emit textureChanged();
		if (old) old->deleteLater();
	}

private:
	QSGTexture *m_texture = nullptr;
};

GridSource::GridSource(QQuickItem *parent) : QQuickItem(parent) {
	setFlag(ItemHasContents, true);
	m_retry.setSingleShot(true);
	m_retry.setInterval(1000);
	connect(&m_retry, &QTimer::timeout, this, &GridSource::connectSocket);
	const QByteArray runtime = qgetenv("XDG_RUNTIME_DIR");
	m_socket = QString::fromLocal8Bit(runtime.isEmpty() ? QByteArray("/tmp") : runtime) + QStringLiteral("/yudaemond-grid.sock");
}

GridSource::~GridSource() {
	if (m_conn) m_conn->abort();
	delete m_provider;
}

void GridSource::setLive(bool value) {
	if (m_live == value) return;
	m_live = value;
	emit liveChanged();
	if (!isComponentComplete()) return;
	if (m_live) {
		connectSocket();
	} else {
		m_retry.stop();
		if (m_conn) m_conn->abort();
		loadSnapshot();
	}
}

void GridSource::setSocket(const QString &value) {
	if (m_socket == value || value.isEmpty()) return;
	m_socket = value;
	emit socketChanged();
	if (isComponentComplete() && m_live) connectSocket();
}

void GridSource::setSnapshot(const QString &value) {
	if (m_snapshot == value) return;
	m_snapshot = value;
	emit snapshotChanged();
	if (isComponentComplete()) loadSnapshot();
}

void GridSource::setGlyphs(const QUrl &value) {
	if (m_glyphs == value) return;
	m_glyphs = value;
	m_map = Map();
	emit glyphsChanged();
}

void GridSource::componentComplete() {
	QQuickItem::componentComplete();
	loadSnapshot();
	if (m_live) connectSocket();
}

void GridSource::connectSocket() {
	if (!m_live) return;
	if (!m_conn) {
		m_conn = new QLocalSocket(this);
		connect(m_conn, &QLocalSocket::readyRead, this, &GridSource::readSocket);
		connect(m_conn, &QLocalSocket::stateChanged, this, [this](QLocalSocket::LocalSocketState state) {
			if (state != QLocalSocket::UnconnectedState) return;
			m_buffer.clear();
			if (m_live) m_retry.start();
		});
	}
	m_conn->abort();
	m_buffer.clear();
	m_conn->connectToServer(m_socket, QIODevice::ReadWrite);
}

void GridSource::readSocket() {
	m_buffer.append(m_conn->readAll());
	QByteArray latest;
	while (m_buffer.size() >= kHeader) {
		const uchar *head = reinterpret_cast<const uchar *>(m_buffer.constData());
		const int cols = qFromLittleEndian<quint16>(head + 9);
		const int rows = qFromLittleEndian<quint16>(head + 11);
		if (qFromLittleEndian<quint32>(head) != kMagic || head[4] != kVersion || cols <= 0 || rows <= 0 || cols > kMaxCols || rows > kMaxRows) {
			m_conn->abort();
			m_buffer.clear();
			m_retry.start();
			return;
		}
		const qsizetype length = kHeader + qsizetype(cols) * rows * kCell;
		if (m_buffer.size() < length) break;
		latest = m_buffer.left(length);
		m_buffer.remove(0, length);
	}
	if (!latest.isEmpty()) take(latest);
}

void GridSource::loadSnapshot() {
	if (m_snapshot.isEmpty() || m_ready) return;
	QFile file(m_snapshot.startsWith(QStringLiteral("file://")) ? QUrl(m_snapshot).toLocalFile() : m_snapshot);
	if (!file.open(QIODevice::ReadOnly)) return;
	take(file.read(kHeader + qsizetype(kMaxCols) * kMaxRows * kCell));
}

bool GridSource::loadMap(const QString &name) {
	if (m_map.name == name && m_map.cols > 0) return true;
	QFile file(m_glyphs.toLocalFile() + QLatin1Char('/') + name + QStringLiteral(".map"));
	if (!file.open(QIODevice::ReadOnly | QIODevice::Text)) return false;
	const QList<QByteArray> words = file.readAll().simplified().split(' ');
	if (words.size() < 5) return false;
	Map map;
	map.name = name;
	map.cols = words[0].toInt();
	map.rows = words[1].toInt();
	map.glyphW = words[2].toInt();
	map.glyphH = words[3].toInt();
	for (qsizetype at = 4; at < words.size() && at - 4 < 65535; at++) {
		bool ok = false;
		const uint cp = words[at].toUInt(&ok, 16);
		if (ok && !map.index.contains(cp)) map.index.insert(cp, quint16(at - 4));
	}
	for (uint cp : { 0x25A1u, 0x25A0u, uint('?') }) {
		if (map.index.contains(cp)) {
			map.fallback = map.index.value(cp);
			break;
		}
	}
	if (map.cols <= 0 || map.rows <= 0 || map.glyphW <= 0 || map.glyphH <= 0) return false;
	m_map = map;
	return true;
}

bool GridSource::parseFrame(const QByteArray &frame, const QHash<uint, quint16> &glyphs, quint16 fallback, QImage *cells, quint32 *seq, int *cols, int *rows, int *atlas, int *cellW, int *cellH, quint32 *bg) {
	if (frame.size() < kHeader) return false;
	const uchar *head = reinterpret_cast<const uchar *>(frame.constData());
	if (qFromLittleEndian<quint32>(head) != kMagic || head[4] != kVersion) return false;
	*seq = qFromLittleEndian<quint32>(head + 5);
	*cols = qFromLittleEndian<quint16>(head + 9);
	*rows = qFromLittleEndian<quint16>(head + 11);
	*atlas = head[13];
	*cellW = qFromLittleEndian<quint16>(head + 14);
	*cellH = qFromLittleEndian<quint16>(head + 16);
	*bg = qFromLittleEndian<quint32>(head + 18);
	if (*cols <= 0 || *rows <= 0 || *cols > kMaxCols || *rows > kMaxRows) return false;
	if (frame.size() < kHeader + qsizetype(*cols) * *rows * kCell) return false;
	if (cells->width() != *cols * 3 || cells->height() != *rows) *cells = QImage(*cols * 3, *rows, QImage::Format_RGBX8888);
	const quint16 blank = glyphs.value(' ', 0);
	for (int row = 0; row < *rows; row++) {
		uchar *line = cells->scanLine(row);
		for (int col = 0; col < *cols; col++) {
			const uchar *cell = head + kHeader + (qsizetype(row) * *cols + col) * kCell;
			const quint32 cp = qFromLittleEndian<quint32>(cell);
			const quint32 fg = qFromLittleEndian<quint32>(cell + 4);
			const quint32 back = qFromLittleEndian<quint32>(cell + 8);
			const bool empty = cp == 0 || cp == ' ';
			const quint16 glyph = empty ? blank : glyphs.value(cp, fallback);
			uchar *out = line + col * 12;
			out[0] = uchar(fg >> 16);
			out[1] = uchar(fg >> 8);
			out[2] = uchar(fg);
			out[3] = 255;
			const bool fallbackBg = back == kDefaultBg;
			out[4] = fallbackBg ? 0 : uchar(back >> 16);
			out[5] = fallbackBg ? 0 : uchar(back >> 8);
			out[6] = fallbackBg ? 0 : uchar(back);
			out[7] = 255;
			out[8] = uchar(glyph & 0xff);
			out[9] = uchar(glyph >> 8);
			out[10] = uchar((fallbackBg ? 128 : 0) | (empty ? 64 : 0));
			out[11] = 255;
		}
	}
	return true;
}

void GridSource::take(const QByteArray &frame) {
	if (frame.size() < kHeader) return;
	const int atlasId = uchar(frame.at(13));
	const QString name = QString::fromLatin1(kAtlases[atlasId < 2 ? atlasId : 0]);
	if (!loadMap(name)) return;

	quint32 seq = 0, bg = 0;
	int cols = 0, rows = 0, atlas = 0, cellW = 0, cellH = 0;
	if (!parseFrame(frame, m_map.index, m_map.fallback, &m_cells, &seq, &cols, &rows, &atlas, &cellW, &cellH, &bg)) return;

	const QColor background = QColor::fromRgb(bg >> 16 & 0xff, bg >> 8 & 0xff, bg & 0xff);
	const bool shape = !m_ready || cols != m_cols || rows != m_rows || cellW != m_cellW || cellH != m_cellH || name != m_atlas || background != m_background;
	m_ready = true;
	m_cols = cols;
	m_rows = rows;
	m_cellW = cellW;
	m_cellH = cellH;
	m_atlas = name;
	m_background = background;
	m_seq = seq;
	m_dirty = true;
	if (shape) emit gridChanged();
	emit updated();
	update();
}

QSGTextureProvider *GridSource::textureProvider() const {
	if (!m_provider) {
		m_provider = new GridTexture;
		QMetaObject::invokeMethod(const_cast<GridSource *>(this), [self = const_cast<GridSource *>(this)]() {
			self->m_dirty = true;
			self->update();
		}, Qt::QueuedConnection);
	}
	return m_provider;
}

QSGNode *GridSource::updatePaintNode(QSGNode *node, UpdatePaintNodeData *) {
	delete node;
	if (!m_dirty || !m_provider || m_cells.isNull() || !window()) return nullptr;
	m_dirty = false;
	QSGTexture *texture = window()->createTextureFromImage(m_cells);
	texture->setFiltering(QSGTexture::Nearest);
	m_provider->swap(texture);
	return nullptr;
}

void GridSource::releaseResources() {
	if (m_provider && window()) window()->scheduleRenderJob(new Cleanup(m_provider), QQuickWindow::BeforeSynchronizingStage);
	else delete m_provider;
	m_provider = nullptr;
}
