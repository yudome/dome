#include "face.h"

#include <QQuickWindow>
#include <QSGGeometryNode>
#include <QSGMaterial>
#include <cstring>

namespace {

constexpr const char *dyes[] = {"top", "low", "spot", "dark"};
constexpr QRgb violet[] = {0xfff2b4ff, 0xff9168ff, 0xff6242fa, 0xff1a0349};

constexpr const char *moods[] = {"idle", "listening", "thinking", "working", "blocked", "error", "done", "controlling"};
static_assert(std::size(moods) == FaceMotion::Count);

struct Uniforms {
	float t = 0;
	float voice = 0;
	float open = 1;
	float px = 0;
	float zoom = 1;
	float small = 0;
	float own = 0;
	float weights[8] = {};
	float look[2] = {};
	float drift[2] = {};
	float say[4] = {};
	float colors[4][4] = {};
};
static_assert(sizeof(Uniforms) == 224 - 68);

class FaceShader : public QSGMaterialShader {
public:
	FaceShader() {
		setShaderFileName(VertexStage, QStringLiteral(":/yudae/shaders/face.vert.qsb"));
		setShaderFileName(FragmentStage, QStringLiteral(":/yudae/shaders/face.frag.qsb"));
	}

	bool updateUniformData(RenderState &state, QSGMaterial *material, QSGMaterial *) override;
};

class FaceMaterial : public QSGMaterial {
public:
	FaceMaterial() { setFlag(QSGMaterial::Blending | QSGMaterial::NoBatching); }

	QSGMaterialType *type() const override {
		static QSGMaterialType type;
		return &type;
	}
	QSGMaterialShader *createShader(QSGRendererInterface::RenderMode) const override { return new FaceShader; }
	int compare(const QSGMaterial *other) const override { return this == other ? 0 : (this < other ? -1 : 1); }

	Uniforms uniforms;
};

bool FaceShader::updateUniformData(RenderState &state, QSGMaterial *material, QSGMaterial *) {
	char *to = state.uniformData()->data();
	if (state.isMatrixDirty()) {
		const QMatrix4x4 matrix = state.combinedMatrix();
		std::memcpy(to, matrix.constData(), 64);
	}
	const float opacity = state.opacity();
	std::memcpy(to + 64, &opacity, 4);
	std::memcpy(to + 68, &static_cast<FaceMaterial *>(material)->uniforms, sizeof(Uniforms));
	return true;
}

class FaceNode : public QSGGeometryNode {
public:
	FaceNode() : m_geometry(QSGGeometry::defaultAttributes_TexturedPoint2D(), 4) {
		m_geometry.setDrawingMode(QSGGeometry::DrawTriangleStrip);
		setGeometry(&m_geometry);
		setMaterial(&material);
	}

	void setRect(const QRectF &rect) {
		if (rect == m_rect)
			return;
		m_rect = rect;
		QSGGeometry::updateTexturedRectGeometry(&m_geometry, rect, QRectF(-1, 1, 2, -2));
		markDirty(DirtyGeometry);
	}

	FaceMaterial material;

private:
	QSGGeometry m_geometry;
	QRectF m_rect;
};

void put(float *to, const QColor &color) {
	to[0] = color.redF();
	to[1] = color.greenF();
	to[2] = color.blueF();
	to[3] = 1;
}

double smallness(double size) {
	return size <= 44 ? std::clamp(1.5 - size / 44, 0.5, 1.0) : std::clamp((120 - size) / 152, 0.0, 0.5);
}

}

Face::Face(QQuickItem *parent) : QQuickItem(parent) {
	setFlag(ItemHasContents);
	for (int i = 0; i < 4; ++i)
		m_colors[i] = QColor::fromRgb(violet[i]);
	m_frame.setSingleShot(true);
	m_frame.setInterval(33);
	connect(&m_frame, &QTimer::timeout, this, &QQuickItem::update);
	m_blink.setSingleShot(true);
	m_blink.setInterval(int(FaceMotion::blinkEvery * 1000));
	connect(&m_blink, &QTimer::timeout, this, [this] {
		if (!isVisible() || m_paused)
			return;
		m_motion.blink();
		wake();
	});
}

template <typename T> void Face::take(T &field, const T &value) {
	if (field == value)
		return;
	field = value;
	wake();
	emit changed();
}

void Face::setMood(const QString &value) {
	for (int i = 0; i < FaceMotion::Count; ++i)
		if (value == QLatin1String(moods[i]))
			m_motion.state = FaceMotion::State(i);
	take(m_mood, value);
}

void Face::setDye(const QVariantMap &value) {
	for (int i = 0; i < 4; ++i) {
		const QColor color(value.value(QLatin1String(dyes[i])).toString());
		m_colors[i] = color.isValid() ? color : QColor::fromRgb(violet[i]);
	}
	m_tint = value.value(QStringLiteral("tinted")).toBool() ? QColor(value.value(QStringLiteral("say")).toString()) : QColor();
	take(m_dye, value);
}

void Face::aim(double &field, qreal value) { take(field, std::isfinite(value) ? std::clamp<double>(value, -1, 1) : 0.0); }
void Face::setLookX(qreal value) { aim(m_motion.lookToX, value); }
void Face::setLookY(qreal value) { aim(m_motion.lookToY, value); }
void Face::setLean(qreal value) { aim(m_motion.leanTo, value); }
void Face::setVoice(qreal value) { aim(m_motion.voiceTo, value); }
void Face::setShadow(bool value) { take(m_shadow, value); }
void Face::setPaused(bool value) { take(m_paused, value); }
void Face::setFrozenAt(qreal value) { take(m_frozenAt, value); }

void Face::wake() {
	if (!m_moving)
		m_since.invalidate();
	m_moving = true;
	update();
}

void Face::next() {
	if (m_paused || m_frozenAt >= 0 || !isVisible())
		return;
	if (m_moving && m_motion.calm) {
		if (!m_frame.isActive())
			m_frame.start();
	} else if (m_moving)
		update();
	else if (m_motion.blinks() && !m_blink.isActive())
		m_blink.start();
}

void Face::geometryChange(const QRectF &next, const QRectF &prev) {
	QQuickItem::geometryChange(next, prev);
	wake();
}

void Face::itemChange(ItemChange change, const ItemChangeData &data) {
	if (change == ItemSceneChange) {
		disconnect(m_swapped);
		if (data.window)
			m_swapped = connect(data.window, &QQuickWindow::frameSwapped, this, &Face::next, Qt::QueuedConnection);
	}
	if (change == ItemSceneChange || change == ItemVisibleHasChanged || change == ItemDevicePixelRatioHasChanged)
		wake();
	QQuickItem::itemChange(change, data);
}

QSGNode *Face::updatePaintNode(QSGNode *old, UpdatePaintNodeData *) {
	auto *node = static_cast<FaceNode *>(old);
	const double size = std::min(width(), height());
	if (size <= 0) {
		delete node;
		return nullptr;
	}
	if (!node)
		node = new FaceNode;

	const double elapsed = m_since.isValid() ? std::min(0.05, m_since.nsecsElapsed() / 1e9) : 0;
	m_since.start();
	const double small = smallness(size);
	m_motion.calm = small >= 0.9;
	if (m_frozenAt < 0 && !m_paused)
		m_moving = m_motion.advance(elapsed);

	Uniforms &u = node->material.uniforms;
	const bool frozen = m_frozenAt >= 0;
	u.t = frozen ? m_frozenAt : m_motion.clock;
	u.voice = frozen ? m_motion.voiceTo : m_motion.voice;
	u.open = frozen ? 1 : m_motion.open();
	u.zoom = m_shadow ? 1 : 0.53;
	u.px = 2.1 / (size * window()->effectiveDevicePixelRatio()) * u.zoom;
	u.small = m_shadow ? 0 : small;
	u.own = m_tint.isValid();
	for (int i = 0; i < FaceMotion::Count; ++i)
		u.weights[i] = frozen ? i == m_motion.state : m_motion.weights[i];
	u.look[0] = frozen ? m_motion.lookToX : m_motion.lookX;
	u.look[1] = frozen ? m_motion.lookToY : m_motion.lookY;
	u.drift[0] = frozen ? m_motion.leanTo : m_motion.lean;
	put(u.say, m_tint.isValid() ? m_tint : QColor(Qt::white));
	for (int i = 0; i < 4; ++i)
		put(u.colors[i], m_colors[i]);

	node->setRect(QRectF((width() - size) / 2, (height() - size) / 2, size, size));
	node->markDirty(QSGNode::DirtyMaterial);
	return node;
}
