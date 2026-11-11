-- RUN: %dhall --normalize < %s | FileCheck %s
-- CHECK: 42
missing ? missing ? 42
