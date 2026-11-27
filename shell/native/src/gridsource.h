#pragma once

#include <QHash>
#include <QImage>
#include <QLocalSocket>
#include <QQuickItem>
#include <QTimer>
#include <QtQml/qqmlregistration.h>

class GridTexture;

class GridSource : public QQuickItem {
	Q_OBJECT
	QML_ELEMENT
	Q_PROPERTY(bool live READ live WRITE setLive NOTIFY liveChanged)
	Q_PROPERTY(QString socket READ socket WRITE setSocket NOTIFY socketChanged)
	Q_PROPERTY(QString snapshot READ snapshot WRITE setSnapshot NOTIFY snapshotChanged)
	Q_PROPERTY(QUrl glyphs READ glyphs WRITE setGlyphs NOTIFY glyphsChanged)
	Q_PROPERTY(bool ready READ ready NOTIFY gridChanged)
	Q_PROPERTY(int cols READ cols NOTIFY gridChanged)
	Q_PROPERTY(int rows READ rows NOTIFY gridChanged)
	Q_PROPERTY(int cellW READ cellW NOTIFY gridChanged)
	Q_PROPERTY(int cellH READ cellH NOTIFY gridChanged)
	Q_PROPERTY(QString atlas READ atlas NOTIFY gridChanged)
	Q_PROPERTY(int atlasCols READ atlasCols NOTIFY gridChanged)
	Q_PROPERTY(int atlasRows READ atlasRows NOTIFY gridChanged)
	Q_PROPERTY(int glyphW READ glyphW NOTIFY gridChanged)
	Q_PROPERTY(int glyphH READ glyphH NOTIFY gridChanged)
	Q_PROPERTY(QColor background READ background NOTIFY gridChanged)
	Q_PROPERTY(int seq READ seq NOTIFY updated)

public:
	explicit GridSource(QQuickItem *parent = nullptr);
	~GridSource() override;

	bool live() const { return m_live; }
	void setLive(bool value);
	QString socket() const { return m_socket; }
	void setSocket(const QString &value);
	QString snapshot() const { return m_snapshot; }
	void setSnapshot(const QString &value);
	QUrl glyphs() const { return m_glyphs; }
	void setGlyphs(const QUrl &value);

	bool ready() const { return m_ready; }
	int cols() const { return m_cols; }
	int rows() const { return m_rows; }
	int cellW() const { return m_cellW; }
	int cellH() const { return m_cellH; }
	QString atlas() const { return m_atlas; }
	int atlasCols() const { return m_map.cols; }
	int atlasRows() const { return m_map.rows; }
	int glyphW() const { return m_map.glyphW; }
	int glyphH() const { return m_map.glyphH; }
	QColor background() const { return m_background; }
	int seq() const { return int(m_seq); }

	bool isTextureProvider() const override { return true; }
	QSGTextureProvider *textureProvider() const override;

	static bool parseFrame(const QByteArray &frame, const QHash<uint, quint16> &glyphs, quint16 fallback, QImage *cells, quint32 *seq, int *cols, int *rows, int *atlas, int *cellW, int *cellH, quint32 *bg);

signals:
	void liveChanged();
	void socketChanged();
	void snapshotChanged();
	void glyphsChanged();
	void gridChanged();
	void updated();

protected:
	QSGNode *updatePaintNode(QSGNode *node, UpdatePaintNodeData *) override;
	void releaseResources() override;
	void componentComplete() override;

private:
	struct Map {
		QString name;
		int cols = 0;
		int rows = 0;
		int glyphW = 0;
		int glyphH = 0;
		QHash<uint, quint16> index;
		quint16 fallback = 0;
	};

	void connectSocket();
	void readSocket();
	void loadSnapshot();
	bool loadMap(const QString &name);
	void take(const QByteArray &frame);

	bool m_live = false;
	QString m_socket;
	QString m_snapshot;
	QUrl m_glyphs;
	QLocalSocket *m_conn = nullptr;
	QTimer m_retry;
	QByteArray m_buffer;
	Map m_map;
	QImage m_cells;
	bool m_dirty = false;
	bool m_ready = false;
	quint32 m_seq = 0;
	int m_cols = 0;
	int m_rows = 0;
	int m_cellW = 10;
	int m_cellH = 20;
	QString m_atlas;
	QColor m_background = Qt::black;
	mutable GridTexture *m_provider = nullptr;
};
