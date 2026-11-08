-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 42
42 ? missing
