#include "clip_path.h"

#include <algorithm>
#include <cmath>
#include <string>

#include "whisker_mobile.h"

namespace whisker {

namespace {

winrt::com_ptr<ID2D1Geometry> Ellipse(ID2D1Factory* factory, float cx, float cy, float rx,
                                      float ry) {
  winrt::com_ptr<ID2D1EllipseGeometry> geometry;
  winrt::check_hresult(factory->CreateEllipseGeometry(
      D2D1::Ellipse({cx, cy}, std::max(0.0f, rx), std::max(0.0f, ry)), geometry.put()));
  return geometry.as<ID2D1Geometry>();
}

}  // namespace

ClipPath ClipPath::Read(FrameReader& frame) {
  ClipPath clip;
  clip.reference_box = frame.U32();
  clip.shape_kind = frame.U32();
  switch (clip.shape_kind) {
    case WHISKER_CLIP_SHAPE_INSET:
      clip.values = frame.Lengths<4>();
      clip.radii = CornerRadii::Read(frame);
      break;
    case WHISKER_CLIP_SHAPE_CIRCLE:
      clip.values[0] = clip.values[1] = frame.Length();
      clip.values[2] = frame.Length();
      clip.values[3] = frame.Length();
      break;
    case WHISKER_CLIP_SHAPE_ELLIPSE:
      clip.values = frame.Lengths<4>();
      break;
    case WHISKER_CLIP_SHAPE_PATH:
      clip.even_odd = frame.Bool();
      clip.commands = frame.List([](FrameReader& item) {
        PathCommand command;
        command.kind = item.U32();
        size_t lengths = 0;
        switch (command.kind) {
          case WHISKER_PATH_MOVE_TO:
          case WHISKER_PATH_LINE_TO:
            lengths = 2;
            break;
          case WHISKER_PATH_QUADRATIC_TO:
            lengths = 4;
            break;
          case WHISKER_PATH_CUBIC_TO:
            lengths = 6;
            break;
          default:
            break;
        }
        for (size_t i = 0; i < lengths; ++i) command.points[i] = item.Length();
        return command;
      });
      break;
    default:
      StopApp("a frame has the unknown clip shape " + std::to_string(clip.shape_kind));
  }
  return clip;
}

winrt::com_ptr<ID2D1Geometry> ClipPath::Geometry(ID2D1Factory* factory,
                                                 const BoxGeometry& boxes) const {
  auto const box = reference_box == WHISKER_BACKGROUND_BOX_PADDING   ? boxes.padding.rect
                   : reference_box == WHISKER_BACKGROUND_BOX_CONTENT ? boxes.content.rect
                                                                     : boxes.border.rect;
  float w = box.right - box.left;
  float h = box.bottom - box.top;
  switch (shape_kind) {
    case WHISKER_CLIP_SHAPE_INSET: {
      float left = box.left + values[3].Resolve(w);
      float top = box.top + values[0].Resolve(h);
      auto rect = D2D1::RectF(left, top, std::max(left, box.right - values[1].Resolve(w)),
                              std::max(top, box.bottom - values[2].Resolve(h)));
      return RoundedRect::From(rect, radii).Geometry(factory).as<ID2D1Geometry>();
    }
    case WHISKER_CLIP_SHAPE_CIRCLE: {
      float r = values[0].Resolve(std::hypot(w, h) / std::sqrt(2.0f));
      return Ellipse(factory, box.left + values[2].Resolve(w), box.top + values[3].Resolve(h), r,
                     r);
    }
    case WHISKER_CLIP_SHAPE_ELLIPSE:
      return Ellipse(factory, box.left + values[2].Resolve(w), box.top + values[3].Resolve(h),
                     values[0].Resolve(w), values[1].Resolve(h));
    default:
      break;
  }
  winrt::com_ptr<ID2D1PathGeometry> geometry;
  winrt::check_hresult(factory->CreatePathGeometry(geometry.put()));
  winrt::com_ptr<ID2D1GeometrySink> sink;
  winrt::check_hresult(geometry->Open(sink.put()));
  sink->SetFillMode(even_odd ? D2D1_FILL_MODE_ALTERNATE : D2D1_FILL_MODE_WINDING);
  bool open = false;
  D2D1_POINT_2F current{box.left, box.top};
  D2D1_POINT_2F start = current;
  auto point = [&](const PathCommand& command, int slot) {
    return D2D1_POINT_2F{box.left + command.points[slot].Resolve(w),
                         box.top + command.points[slot + 1].Resolve(h)};
  };
  auto begin = [&] {
    if (open) return;
    sink->BeginFigure(current, D2D1_FIGURE_BEGIN_FILLED);
    start = current;
    open = true;
  };
  for (auto const& command : commands) {
    switch (command.kind) {
      case WHISKER_PATH_MOVE_TO:
        if (open) sink->EndFigure(D2D1_FIGURE_END_OPEN);
        open = false;
        current = point(command, 0);
        break;
      case WHISKER_PATH_LINE_TO:
        begin();
        current = point(command, 0);
        sink->AddLine(current);
        break;
      case WHISKER_PATH_QUADRATIC_TO:
        begin();
        current = point(command, 2);
        sink->AddQuadraticBezier(D2D1::QuadraticBezierSegment(point(command, 0), current));
        break;
      case WHISKER_PATH_CUBIC_TO:
        begin();
        current = point(command, 4);
        sink->AddBezier(D2D1::BezierSegment(point(command, 0), point(command, 2), current));
        break;
      case WHISKER_PATH_CLOSE:
        if (open) sink->EndFigure(D2D1_FIGURE_END_CLOSED);
        open = false;
        current = start;
        break;
      default:
        break;
    }
  }
  if (open) sink->EndFigure(D2D1_FIGURE_END_OPEN);
  winrt::check_hresult(sink->Close());
  return geometry.as<ID2D1Geometry>();
}

}  // namespace whisker
