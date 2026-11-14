-- RUN: %dhall --parse %lang/tests/parser/success/text/singleLineA.dhall | FileCheck %s

-- CHECK: {{"foo"}}
