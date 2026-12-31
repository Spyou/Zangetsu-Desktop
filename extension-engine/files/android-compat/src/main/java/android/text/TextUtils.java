package android.text;

import android.content.Context;
import android.os.Parcel;
import android.os.Parcelable.Creator;
import android.util.Printer;
import java.util.Arrays;
import java.util.Iterator;
import java.util.List;
import java.util.Locale;
import java.util.regex.Pattern;

public class TextUtils {
    public static final int CAP_MODE_CHARACTERS = 4096;
    public static final int CAP_MODE_WORDS = 8192;
    public static final int CAP_MODE_SENTENCES = 16384;
    public static final int SAFE_STRING_FLAG_TRIM = 1;
    public static final int SAFE_STRING_FLAG_SINGLE_LINE = 2;
    public static final int SAFE_STRING_FLAG_FIRST_LINE = 4;
    public static final Creator<CharSequence> CHAR_SEQUENCE_CREATOR = new Creator<CharSequence>() {
        public CharSequence createFromParcel(Parcel p) {
            throw new UnsupportedOperationException("TextUtils.CHAR_SEQUENCE_CREATOR: Parcel is not available in this engine");
        }

        public CharSequence[] newArray(int size) {
            return new CharSequence[size];
        }
    };
    private static final String[] EMPTY_STRING_ARRAY = new String[0];
    private static final String ELLIPSIS = "…";

    private TextUtils() {
    }

    public static void getChars(CharSequence s, int start, int end, char[] dest, int destoff) {
        if (s instanceof String) {
            ((String)s).getChars(start, end, dest, destoff);
        } else if (s instanceof StringBuffer) {
            ((StringBuffer)s).getChars(start, end, dest, destoff);
        } else if (s instanceof StringBuilder) {
            ((StringBuilder)s).getChars(start, end, dest, destoff);
        } else {
            for (int i = start; i < end; i++) {
                dest[destoff++] = s.charAt(i);
            }
        }
    }

    public static int indexOf(CharSequence s, char ch) {
        return indexOf(s, ch, 0);
    }

    public static int indexOf(CharSequence s, char ch, int start) {
        return s instanceof String ? ((String)s).indexOf(ch, start) : indexOf(s, ch, start, s.length());
    }

    public static int indexOf(CharSequence s, char ch, int start, int end) {
        if (start < 0) {
            start = 0;
        }

        for (int i = start; i < end; i++) {
            if (s.charAt(i) == ch) {
                return i;
            }
        }

        return -1;
    }

    public static int lastIndexOf(CharSequence s, char ch) {
        return lastIndexOf(s, ch, s.length() - 1);
    }

    public static int lastIndexOf(CharSequence s, char ch, int last) {
        return s instanceof String ? ((String)s).lastIndexOf(ch, last) : lastIndexOf(s, ch, 0, last);
    }

    public static int lastIndexOf(CharSequence s, char ch, int start, int last) {
        if (last < 0) {
            return -1;
        } else {
            if (last >= s.length()) {
                last = s.length() - 1;
            }

            if (start < 0) {
                start = 0;
            }

            for (int i = last; i >= start; i--) {
                if (s.charAt(i) == ch) {
                    return i;
                }
            }

            return -1;
        }
    }

    public static int indexOf(CharSequence s, CharSequence needle) {
        return indexOf(s, needle, 0, s.length());
    }

    public static int indexOf(CharSequence s, CharSequence needle, int start) {
        return indexOf(s, needle, start, s.length());
    }

    public static int indexOf(CharSequence s, CharSequence needle, int start, int end) {
        int nlen = needle.length();
        if (nlen == 0) {
            return start;
        } else {
            char c = needle.charAt(0);

            while (true) {
                start = indexOf(s, c, start);
                if (start > end - nlen) {
                    return -1;
                }

                if (start < 0) {
                    return -1;
                }

                if (regionMatches(s, start, needle, 0, nlen)) {
                    return start;
                }

                start++;
            }
        }
    }

    public static boolean regionMatches(CharSequence one, int toffset, CharSequence two, int ooffset, int len) {
        if (toffset >= 0 && ooffset >= 0 && toffset + len <= one.length() && ooffset + len <= two.length()) {
            for (int i = 0; i < len; i++) {
                if (one.charAt(toffset + i) != two.charAt(ooffset + i)) {
                    return false;
                }
            }

            return true;
        } else {
            return false;
        }
    }

    public static String substring(CharSequence source, int start, int end) {
        if (source instanceof String) {
            return ((String)source).substring(start, end);
        } else if (source instanceof StringBuilder) {
            return ((StringBuilder)source).substring(start, end);
        } else if (source instanceof StringBuffer) {
            return ((StringBuffer)source).substring(start, end);
        } else {
            char[] temp = new char[end - start];
            getChars(source, start, end, temp, 0);
            return new String(temp);
        }
    }

    public static String join(CharSequence delimiter, Object[] tokens) {
        int length = tokens.length;
        if (length == 0) {
            return "";
        } else {
            StringBuilder sb = new StringBuilder();
            sb.append(tokens[0]);

            for (int i = 1; i < length; i++) {
                sb.append(delimiter);
                sb.append(tokens[i]);
            }

            return sb.toString();
        }
    }

    public static String join(CharSequence delimiter, Iterable tokens) {
        Iterator<?> it = tokens.iterator();
        if (!it.hasNext()) {
            return "";
        } else {
            StringBuilder sb = new StringBuilder();
            sb.append(it.next());

            while (it.hasNext()) {
                sb.append(delimiter);
                sb.append(it.next());
            }

            return sb.toString();
        }
    }

    public static String[] split(String text, String expression) {
        return text.length() == 0 ? EMPTY_STRING_ARRAY : text.split(expression, -1);
    }

    public static String[] split(String text, Pattern pattern) {
        return text.length() == 0 ? EMPTY_STRING_ARRAY : pattern.split(text, -1);
    }

    public static CharSequence stringOrSpannedString(CharSequence source) {
        if (source == null) {
            return null;
        } else {
            return (CharSequence)(source instanceof Spanned ? source : source.toString());
        }
    }

    public static boolean isEmpty(CharSequence str) {
        return str == null || str.length() == 0;
    }

    public static int getTrimmedLength(CharSequence s) {
        int len = s.length();
        int start = 0;

        while (start < len && s.charAt(start) <= ' ') {
            start++;
        }

        int end = len;

        while (end > start && s.charAt(end - 1) <= ' ') {
            end--;
        }

        return end - start;
    }

    public static boolean equals(CharSequence a, CharSequence b) {
        if (a == b) {
            return true;
        } else {
            int length;
            if (a != null && b != null && (length = a.length()) == b.length()) {
                if (a instanceof String && b instanceof String) {
                    return a.equals(b);
                } else {
                    for (int i = 0; i < length; i++) {
                        if (a.charAt(i) != b.charAt(i)) {
                            return false;
                        }
                    }

                    return true;
                }
            } else {
                return false;
            }
        }
    }

    public static CharSequence getReverse(CharSequence source, int start, int end) {
        return new StringBuilder(source.subSequence(start, end)).reverse().toString();
    }

    public static void writeToParcel(CharSequence cs, Parcel p, int parcelableFlags) {
        throw new UnsupportedOperationException("TextUtils.writeToParcel: Parcel is not available in this engine");
    }

    public static void dumpSpans(CharSequence cs, Printer printer, String prefix) {
        if (cs instanceof Spanned sp) {
            Object[] os = sp.getSpans(0, cs.length(), Object.class);

            for (Object o : os) {
                printer.println(
                    prefix
                        + cs.subSequence(sp.getSpanStart(o), sp.getSpanEnd(o))
                        + ": "
                        + Integer.toHexString(System.identityHashCode(o))
                        + " "
                        + o.getClass().getCanonicalName()
                        + " ("
                        + sp.getSpanStart(o)
                        + "-"
                        + sp.getSpanEnd(o)
                        + ") fl=#"
                        + sp.getSpanFlags(o)
                );
            }
        } else {
            printer.println(prefix + cs + ": (no spans)");
        }
    }

    public static CharSequence replace(CharSequence template, String[] sources, CharSequence[] destinations) {
        StringBuilder sb = new StringBuilder(template);
        int[] starts = new int[sources.length];
        int[] ends = new int[sources.length];
        String text = template.toString();

        for (int i = 0; i < sources.length; i++) {
            int where = text.indexOf(sources[i]);
            starts[i] = where;
            ends[i] = where < 0 ? -1 : where + sources[i].length();
        }

        Integer[] order = new Integer[sources.length];

        for (int i = 0; i < order.length; i++) {
            order[i] = i;
        }

        Arrays.sort(order, (x, y) -> Integer.compare(starts[y], starts[x]));
        for (int i : order) {
            if (starts[i] >= 0) {
                sb.replace(starts[i], ends[i], String.valueOf(destinations[i]));
            }
        }

        return sb.toString();
    }

    public static CharSequence expandTemplate(CharSequence template, CharSequence... values) {
        if (values.length > 9) {
            throw new IllegalArgumentException("max of 9 values are supported");
        } else {
            StringBuilder ssb = new StringBuilder(template);

            try {
                int i = 0;

                while (i < ssb.length()) {
                    if (ssb.charAt(i) == '^') {
                        char next = ssb.charAt(i + 1);
                        if (next == '^') {
                            ssb.delete(i + 1, i + 2);
                            i++;
                            continue;
                        }

                        if (Character.isDigit(next)) {
                            int which = Character.getNumericValue(next) - 1;
                            if (which < 0) {
                                throw new IllegalArgumentException("template requests value ^" + (which + 1));
                            }

                            if (which >= values.length) {
                                throw new IllegalArgumentException("template requests value ^" + (which + 1) + "; only " + values.length + " provided");
                            }

                            ssb.replace(i, i + 2, String.valueOf(values[which]));
                            i += values[which].length();
                            continue;
                        }
                    }

                    i++;
                }
            } catch (IndexOutOfBoundsException ignored) {
            }

            return ssb.toString();
        }
    }

    public static int getOffsetBefore(CharSequence text, int offset) {
        if (offset == 0) {
            return 0;
        } else if (offset == 1) {
            return 0;
        } else {
            char c = text.charAt(offset - 1);
            if (c >= '\udc00' && c <= '\udfff') {
                char c1 = text.charAt(offset - 2);
                if (c1 >= '\ud800' && c1 <= '\udbff') {
                    return offset - 2;
                }
            }

            return offset - 1;
        }
    }

    public static int getOffsetAfter(CharSequence text, int offset) {
        int len = text.length();
        if (offset == len) {
            return len;
        } else if (offset == len - 1) {
            return len;
        } else {
            char c = text.charAt(offset);
            if (c >= '\ud800' && c <= '\udbff') {
                char c1 = text.charAt(offset + 1);
                if (c1 >= '\udc00' && c1 <= '\udfff') {
                    return offset + 2;
                }
            }

            return offset + 1;
        }
    }

    public static void copySpansFrom(Spanned source, int start, int end, Class kind, Spannable dest, int destoff) {
        if (kind == null) {
            kind = Object.class;
        }

        Object[] spans = source.getSpans(start, end, kind);

        for (Object span : spans) {
            int st = source.getSpanStart(span);
            int en = source.getSpanEnd(span);
            int fl = source.getSpanFlags(span);
            if (st < start) {
                st = start;
            }

            if (en > end) {
                en = end;
            }

            dest.setSpan(span, st - start + destoff, en - start + destoff, fl);
        }
    }

    public static CharSequence ellipsize(CharSequence text, TextPaint p, float avail, TextUtils.TruncateAt where) {
        return ellipsize(text, p, avail, where, false, null);
    }

    public static CharSequence ellipsize(
        CharSequence text, TextPaint paint, float avail, TextUtils.TruncateAt where, boolean preserveLength, TextUtils.EllipsizeCallback callback
    ) {
        if (callback != null) {
            callback.ellipsized(0, 0);
        }

        return text;
    }

    public static CharSequence listEllipsize(Context context, List<CharSequence> elements, String separator, TextPaint paint, float avail, int moreId) {
        return elements == null ? "" : join(separator == null ? ", " : separator, elements);
    }

    public static CharSequence commaEllipsize(CharSequence text, TextPaint p, float avail, String oneMore, String more) {
        return text;
    }

    public static String htmlEncode(String s) {
        StringBuilder sb = new StringBuilder();

        for (int i = 0; i < s.length(); i++) {
            char c = s.charAt(i);
            switch (c) {
                case '"':
                    sb.append("&quot;");
                    break;
                case '&':
                    sb.append("&amp;");
                    break;
                case '\'':
                    sb.append("&#39;");
                    break;
                case '<':
                    sb.append("&lt;");
                    break;
                case '>':
                    sb.append("&gt;");
                    break;
                default:
                    sb.append(c);
            }
        }

        return sb.toString();
    }

    public static CharSequence concat(CharSequence... text) {
        if (text.length == 0) {
            return "";
        } else if (text.length == 1) {
            return text[0];
        } else {
            StringBuilder sb = new StringBuilder();

            for (CharSequence piece : text) {
                sb.append(piece);
            }

            return sb.toString();
        }
    }

    public static boolean isGraphic(CharSequence str) {
        int len = str.length();
        int i = 0;

        while (i < len) {
            int cp = Character.codePointAt(str, i);
            if (isGraphicType(Character.getType(cp))) {
                return true;
            }

            i += Character.charCount(cp);
        }

        return false;
    }

    public static boolean isGraphic(char c) {
        return isGraphicType(Character.getType(c));
    }

    private static boolean isGraphicType(int gc) {
        return gc != 15 && gc != 16 && gc != 19 && gc != 0 && gc != 13 && gc != 14 && gc != 12;
    }

    public static boolean isDigitsOnly(CharSequence str) {
        int len = str.length();
        int i = 0;

        while (i < len) {
            int cp = Character.codePointAt(str, i);
            if (!Character.isDigit(cp)) {
                return false;
            }

            i += Character.charCount(cp);
        }

        return true;
    }

    public static int getCapsMode(CharSequence cs, int off, int reqModes) {
        if (off < 0) {
            return 0;
        } else {
            int mode = 0;
            if ((reqModes & CAP_MODE_CHARACTERS) != 0) {
                mode |= CAP_MODE_CHARACTERS;
            }

            if ((reqModes & (CAP_MODE_WORDS | CAP_MODE_SENTENCES)) == 0) {
                return mode;
            } else {
                int i;
                for (i = off; i > 0; i--) {
                    char c = cs.charAt(i - 1);
                    if (c != '"' && c != '\'' && Character.getType(c) != 21) {
                        break;
                    }
                }

                int j = i;

                char c;
                while (j > 0 && ((c = cs.charAt(j - 1)) == ' ' || c == '\t')) {
                    j--;
                }

                if (j == 0 || cs.charAt(j - 1) == '\n') {
                    return mode | CAP_MODE_WORDS;
                } else if ((reqModes & CAP_MODE_SENTENCES) == 0) {
                    if (i != j) {
                        mode |= CAP_MODE_WORDS;
                    }

                    return mode;
                } else if (i == j) {
                    return mode;
                } else {
                    while (j > 0) {
                        c = cs.charAt(j - 1);
                        if (c != '"' && c != '\'' && Character.getType(c) != 22) {
                            break;
                        }

                        j--;
                    }

                    if (j > 0) {
                        c = cs.charAt(j - 1);
                        if (c == '.' || c == '?' || c == '!') {
                            if (c == '.') {
                                for (int k = j - 2; k >= 0; k--) {
                                    c = cs.charAt(k);
                                    if (c == '.') {
                                        return mode;
                                    }

                                    if (!Character.isLetter(c)) {
                                        break;
                                    }
                                }
                            }

                            return mode | CAP_MODE_SENTENCES;
                        }
                    }

                    return mode;
                }
            }
        }
    }

    public static int getLayoutDirectionFromLocale(Locale locale) {
        if (locale != null && !locale.equals(Locale.ROOT)) {
            String script = locale.getScript();
            if ("Arab".equals(script)
                || "Hebr".equals(script)
                || "Thaa".equals(script)
                || "Syrc".equals(script)
                || "Nkoo".equals(script)
                || "Adlm".equals(script)
                || "Rohg".equals(script)) {
                return 1;
            } else if (!script.isEmpty()) {
                return 0;
            } else {
                switch (locale.getLanguage()) {
                    case "ar":
                    case "fa":
                    case "he":
                    case "iw":
                    case "ur":
                    case "yi":
                    case "ji":
                    case "ps":
                    case "sd":
                    case "ug":
                    case "dv":
                    case "ckb":
                    case "ku":
                        return 1;
                    default:
                        return 0;
                }
            }
        } else {
            return 0;
        }
    }

    public static CharSequence makeSafeForPresentation(String unclippedString, int maxCharactersToConsider, float ellipsizeDip, int flags) {
        boolean onlyKeepFirstLine = (flags & 4) != 0;
        boolean forceSingleLine = (flags & 2) != 0;
        boolean trim = (flags & 1) != 0;
        if (unclippedString == null) {
            throw new NullPointerException("unclippedString");
        } else if (maxCharactersToConsider < 0) {
            throw new IllegalArgumentException("maxCharactersToConsider must be at least 0");
        } else if (ellipsizeDip < 0.0F) {
            throw new IllegalArgumentException("ellipsizeDip must be at least 0");
        } else if (onlyKeepFirstLine && forceSingleLine) {
            throw new IllegalArgumentException("Cannot set SAFE_STRING_FLAG_SINGLE_LINE and SAFE_STRING_FLAG_FIRST_LINE at the same time");
        } else {
            String text = unclippedString;
            if (maxCharactersToConsider > 0 && unclippedString.length() > maxCharactersToConsider) {
                text = unclippedString.substring(0, maxCharactersToConsider);
            }

            if (onlyKeepFirstLine) {
                int lineBreak = text.indexOf(10);
                if (lineBreak >= 0) {
                    text = text.substring(0, lineBreak);
                }
            }

            if (forceSingleLine) {
                text = text.replace('\n', ' ').replace('\r', ' ');
            }

            if (trim) {
                text = text.trim();
            }

            return text;
        }
    }

    public interface EllipsizeCallback {
        void ellipsized(int start, int end);
    }

    public static class SimpleStringSplitter implements TextUtils.StringSplitter, Iterator<String> {
        private String mString;
        private final char mDelimiter;
        private int mPosition;
        private int mLength;

        public SimpleStringSplitter(char delimiter) {
            this.mDelimiter = delimiter;
        }

        @Override
        public void setString(String string) {
            this.mString = string;
            this.mPosition = 0;
            this.mLength = this.mString.length();
        }

        @Override
        public Iterator<String> iterator() {
            return this;
        }

        @Override
        public boolean hasNext() {
            return this.mPosition < this.mLength;
        }

        public String next() {
            int end = this.mString.indexOf(this.mDelimiter, this.mPosition);
            if (end == -1) {
                end = this.mLength;
            }

            String nextString = this.mString.substring(this.mPosition, end);
            this.mPosition = end + 1;
            return nextString;
        }

        @Override
        public void remove() {
            throw new UnsupportedOperationException();
        }
    }

    public interface StringSplitter extends Iterable<String> {
        void setString(String string);
    }

    public static enum TruncateAt {
        START,
        MIDDLE,
        END,
        MARQUEE;
    }
}
