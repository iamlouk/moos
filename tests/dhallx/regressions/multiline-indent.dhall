-- Regression: multi-line ''...'' literals strip the common indentation
-- (whitespace-only first line dropped; whitespace-only last line removed but
-- keeps its newline; empty lines don't constrain the indent)
-- RUN: %dhall --text < %s | FileCheck %s
-- CHECK: hello
-- CHECK:   world
-- CHECK: end
''
  hello
    world

  end
  ''
