-- RUN: %dhall --parse %lang/tests/parser/success/unit/ListLitNonEmptyA.dhall | FileCheck %s

-- CHECK: {{\[x, y\]}}
