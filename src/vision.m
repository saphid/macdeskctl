#import <Vision/Vision.h>
// Return owned JSON. Pixel coordinates use a top-left origin.
char *bs_vision(const void *bytes, size_t len, double w, double h) {
    @autoreleasepool {
        NSData *data = [NSData dataWithBytesNoCopy:(void *)bytes length:len freeWhenDone:NO];
        VNImageRequestHandler *handler = [[VNImageRequestHandler alloc] initWithData:data options:@{}];
        VNRecognizeTextRequest *request = [VNRecognizeTextRequest new];
        request.recognitionLevel = VNRequestTextRecognitionLevelFast;
        request.usesLanguageCorrection = NO;
        if (![handler performRequests:@[request] error:nil]) return NULL;
        NSMutableArray *rows = [NSMutableArray array];
        for (VNRecognizedTextObservation *result in request.results) {
            VNRecognizedText *candidate = [result topCandidates:1].firstObject;
            if (!candidate) continue;
            CGRect r = result.boundingBox;
            [rows addObject:@{@"text":candidate.string, @"x":@(lround(CGRectGetMidX(r)*w)),
                @"y":@(lround((1-CGRectGetMidY(r))*h)), @"confidence":@(candidate.confidence)}];
        }
        NSData *json = [NSJSONSerialization dataWithJSONObject:rows options:0 error:nil];
        if (!json) return NULL;
        return strdup([[NSString alloc] initWithData:json encoding:NSUTF8StringEncoding].UTF8String);
    }
}
void bs_free(char *s) { free(s); }
