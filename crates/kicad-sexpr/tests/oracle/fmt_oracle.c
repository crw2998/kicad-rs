/*
 * C oracle for the KiCad double formatters, used by tests/fmt_oracle.rs.
 *
 * Replicates the exact C++ calls in common/string_utils.cpp:
 *   - UIDouble2Str():     snprintf( "%.16f" ) / snprintf( "%.10g" ) + trimming,
 *                         ported verbatim.
 *   - FormatDouble2Str(): fmt::format( "{:.16f}" ) / fmt::format( "{:.10g}" )
 *                         + trimming; libfmt's fixed/general formatting with
 *                         explicit precision is correctly rounded exactly like
 *                         glibc printf, so the equivalent snprintf format
 *                         strings are used here with the C++ trimming loop
 *                         ported verbatim.
 *
 * Protocol: each stdin line is an f64 bit pattern in hex; for each input one
 * output line "FORMAT_RESULT\tUI_RESULT" is produced.
 */

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <stdint.h>
#include <math.h>

/* UIDouble2Str() from common/string_utils.cpp, verbatim. */
static int ui_double_2_str( double aValue, char* out )
{
    char buf[50];
    int  len;

    if( aValue != 0.0 && fabs( aValue ) <= 0.0001 )
    {
        /* For these small values, %f works fine, and %g gives an exponent */
        len = snprintf( buf, sizeof( buf ), "%.16f", aValue );

        while( --len > 0 && buf[len] == '0' )
            buf[len] = '\0';

        if( buf[len] == '.' || buf[len] == ',' )
            buf[len] = '\0';
        else
            ++len;
    }
    else
    {
        len = snprintf( buf, sizeof( buf ), "%.10g", aValue );
    }

    memcpy( out, buf, len );
    out[len] = '\0';
    return len;
}

/* FormatDouble2Str() from common/string_utils.cpp (fmt:: -> snprintf). */
static void format_double_2_str( double aValue, char* out )
{
    char buf[64];

    if( aValue != 0.0 && fabs( aValue ) <= 0.0001 )
    {
        int len = snprintf( buf, sizeof( buf ), "%.16f", aValue );

        /* remove trailing zeros (and the decimal marker if needed) */
        while( len > 0 && buf[len - 1] == '0' )
            buf[--len] = '\0';

        /* if the value was really small we may have just stripped all the
           zeros after the decimal */
        if( len > 0 && buf[len - 1] == '.' )
            buf[--len] = '\0';
    }
    else
    {
        snprintf( buf, sizeof( buf ), "%.10g", aValue );
    }

    strcpy( out, buf );
}

int main( void )
{
    char line[128];
    char a[128];
    char b[128];

    while( fgets( line, sizeof( line ), stdin ) )
    {
        uint64_t bits = strtoull( line, NULL, 16 );
        double   v;
        memcpy( &v, &bits, sizeof( v ) );

        format_double_2_str( v, a );
        ui_double_2_str( v, b );
        printf( "%s\t%s\n", a, b );
    }

    return 0;
}
