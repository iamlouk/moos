-- RUN: %dhall --check %s | FileCheck %s

[1, 2, 3] : List Natural
-- CHECK: List Natural
