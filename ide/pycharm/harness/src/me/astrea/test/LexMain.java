package me.astrea.test;

import com.intellij.psi.tree.IElementType;
import me.astrea.intellij.AstreaLexer;

import java.nio.file.Files;
import java.nio.file.Path;

/**
 * Standalone token dump:
 *   java me.astrea.test.LexMain <file.astrea> [restartOffset]
 * With restartOffset, lexing starts mid-file to emulate the IDE restart path.
 */
public class LexMain {
    public static void main(String[] args) throws Exception {
        String text = Files.readString(Path.of(args[0]));
        int restart = args.length > 1 ? Integer.parseInt(args[1]) : 0;

        AstreaLexer lexer = new AstreaLexer();
        lexer.start(text, restart, text.length(), 0);
        while (lexer.getTokenType() != null) {
            IElementType t = lexer.getTokenType();
            String s = text.substring(lexer.getTokenStart(), lexer.getTokenEnd());
            s = s.replace("\n", "\\n");
            if (s.length() > 40) s = s.substring(0, 37) + "...";
            System.out.printf("%4d-%-4d %-14s %s%n",
                    lexer.getTokenStart(), lexer.getTokenEnd(), t, s);
            lexer.advance();
        }
    }
}
