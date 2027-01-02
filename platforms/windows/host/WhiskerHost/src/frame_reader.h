#pragma once

#include <windows.h>

#include <d2d1_1.h>

#include <array>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <string_view>
#include <vector>

#include "whisker/module.h"

namespace whisker {

// For a frame that cannot be applied, after which the screen would not match the app.
[[noreturn]] void StopApp(std::string_view reason);

struct LengthPercentage {
  float length = 0;
  float fraction = 0;

  float Resolve(float basis) const { return length + fraction * basis; }
};

// Reads the buffer that `frame_bytes.rs` writes. Nothing in it says where an item ends, so an
// item has to be read whole even when the Host has no use for it.
class FrameReader {
 public:
  FrameReader(const uint8_t* bytes, size_t size) : at_(bytes), end_(bytes + size) {}

  bool AtEnd() const { return at_ == end_; }
  FrameReader Take(size_t size) { return {Skip(size), size}; }

  bool Bool() { return Read<uint8_t>() != 0; }
  uint32_t U32() { return Read<uint32_t>(); }
  int32_t I32() { return Read<int32_t>(); }
  uint64_t U64() { return Read<uint64_t>(); }
  float F32() { return Read<float>(); }
  // Borrows the frame.
  std::string_view Text();
  LengthPercentage Length();
  D2D1_COLOR_F Color();
  whisker::Value Value();

  template <size_t N>
  std::array<LengthPercentage, N> Lengths() {
    std::array<LengthPercentage, N> lengths;
    for (auto& length : lengths) length = Length();
    return lengths;
  }

  template <typename Item>
  auto List(Item item) {
    std::vector<decltype(item(*this))> items;
    auto count = U32();
    items.reserve(count);
    for (uint32_t i = 0; i < count; ++i) items.push_back(item(*this));
    return items;
  }

 private:
  const uint8_t* Skip(size_t size) {
    if (size > static_cast<size_t>(end_ - at_)) StopApp("a frame ends in the middle of an item");
    auto start = at_;
    at_ += size;
    return start;
  }

  template <typename T>
  T Read() {
    T value;
    std::memcpy(&value, Skip(sizeof(T)), sizeof(T));
    return value;
  }

  whisker::Value Tagged();

  const uint8_t* at_;
  const uint8_t* end_;
};

}  // namespace whisker
