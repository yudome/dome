#pragma once

#include <QColor>
#include <QElapsedTimer>
#include <QQuickItem>
#include <QTimer>
#include <QVariantMap>
#include <QtQml/qqmlregistration.h>
#include "facemotion.h"

class Face : public QQuickItem {
	Q_OBJECT
	QML_ELEMENT
	Q_PROPERTY(QString mood READ mood WRITE setMood NOTIFY changed)
	Q_PROPERTY(QVariantMap dye READ dye WRITE setDye NOTIFY changed)
	Q_PROPERTY(qreal lookX READ lookX WRITE setLookX NOTIFY changed)
	Q_PROPERTY(qreal lookY READ lookY WRITE setLookY NOTIFY changed)
	Q_PROPERTY(qreal lean READ lean WRITE setLean NOTIFY changed)
	Q_PROPERTY(qreal voice READ voice WRITE setVoice NOTIFY changed)
	Q_PROPERTY(bool shadow READ shadow WRITE setShadow NOTIFY changed)
	Q_PROPERTY(bool paused READ paused WRITE setPaused NOTIFY changed)
	Q_PROPERTY(qreal frozenAt READ frozenAt WRITE setFrozenAt NOTIFY changed)

public:
	explicit Face(QQuickItem *parent = nullptr);

	QString mood() const { return m_mood; }
	QVariantMap dye() const { return m_dye; }
	qreal lookX() const { return m_motion.lookToX; }
	qreal lookY() const { return m_motion.lookToY; }
	qreal lean() const { return m_motion.leanTo; }
	qreal voice() const { return m_motion.voiceTo; }
	bool shadow() const { return m_shadow; }
	bool paused() const { return m_paused; }
	qreal frozenAt() const { return m_frozenAt; }

	void setMood(const QString &value);
	void setDye(const QVariantMap &value);
	void setLookX(qreal value);
	void setLookY(qreal value);
	void setLean(qreal value);
	void setVoice(qreal value);
	void setShadow(bool value);
	void setPaused(bool value);
	void setFrozenAt(qreal value);

signals:
	void changed();

protected:
	QSGNode *updatePaintNode(QSGNode *node, UpdatePaintNodeData *) override;
	void geometryChange(const QRectF &next, const QRectF &prev) override;
	void itemChange(ItemChange change, const ItemChangeData &data) override;

private:
	template <typename T> void take(T &field, const T &value);
	void aim(double &field, qreal value);
	void wake();
	void next();

	FaceMotion m_motion;
	QString m_mood = QStringLiteral("idle");
	QVariantMap m_dye;
	std::array<QColor, 4> m_colors;
	QColor m_tint;
	bool m_shadow = false;
	bool m_paused = false;
	bool m_moving = true;
	qreal m_frozenAt = -1;
	QElapsedTimer m_since;
	QTimer m_blink;
	QTimer m_frame;
	QMetaObject::Connection m_swapped;
};
