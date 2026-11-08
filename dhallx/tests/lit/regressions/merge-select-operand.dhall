-- Regression: merge/toMap operands are select-level: `merge h cfg.a` is
-- `merge h (cfg.a)`
-- RUN: %dhall --parse < %s | FileCheck %s
-- CHECK: merge { None = "" } cfg.a
merge { None = "" } cfg.a
