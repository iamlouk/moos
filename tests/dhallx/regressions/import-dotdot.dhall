-- Regression: `..` in a relative import path must pop the last path
-- segment (``configs/../deps/...`` must not resolve to ``configs/deps/...``)
-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 42
./data/sub/inner.dhall
