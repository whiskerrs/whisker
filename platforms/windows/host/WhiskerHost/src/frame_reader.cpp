#include "frame_reader.h"

#include "paint.h"
#include "whisker_mobile.h"

#include <cstdio>
#include <cstdlib>
#include <string>
#include <utility>

namespace whisker {

void StopApp(std::string_view reason) {
  auto message = "Whisker: " + std::string(reason) + "\n";
  std::fputs(message.c_str(), stderr);
  std::fflush(stderr);
  OutputDebugStringA(message.c_str());
  std::abort();
}

std::string_view FrameReader::Text() {
  auto size = U32();
  return {reinterpret_cast<const char*>(Skip(size)), size};
}

LengthPercentage FrameReader::Length() {
  auto length = F32();
  return {length, F32()};
}

D2D1_COLOR_F FrameReader::Color() {
  if (!Bool()) return NamedColor(Text());
  auto channel = [rgb = U32()](int shift) { return ((rgb >> shift) & 0xFF) / 255.0f; };
  return {channel(16), channel(8), channel(0), F32()};
}

whisker::Value FrameReader::Value() {
  Skip(sizeof(uint32_t));
  return Tagged();
}

whisker::Value FrameReader::Tagged() {
  auto tag = Read<uint8_t>();
  switch (tag) {
    case WHISKER_VALUE_NULL:
      return {};
    case WHISKER_VALUE_BOOL:
      return Bool();
    case WHISKER_VALUE_INT:
      return Read<int64_t>();
    case WHISKER_VALUE_FLOAT:
      return Read<double>();
    case WHISKER_VALUE_STRING:
      return Text();
    case WHISKER_VALUE_BYTES: {
      auto size = U32();
      auto bytes = Skip(size);
      return whisker::Value::Bytes(bytes, bytes + size);
    }
    case WHISKER_VALUE_ARRAY:
      return List([](FrameReader& item) { return item.Tagged(); });
    case WHISKER_VALUE_MAP:
      return List([](FrameReader& item) {
        auto key = std::string(item.Text());
        return std::pair(std::move(key), item.Tagged());
      });
    case WHISKER_VALUE_ERROR:
      return whisker::Value::Error{std::string(Text())};
    default:
      StopApp("a frame has the unknown value " + std::to_string(tag));
  }
}

}  // namespace whisker
